//! The picture and sound groups a game asks this host to hold (`api.assets.groups`).
//!
//! `content/image-assets.json` says what is in each group. The renderer loads a
//! few members per frame, keeps held pictures resident and reports each group's
//! state back as recorded input. A picture that is in no held group still loads
//! the first time something draws with it, and a sound the first time it plays.
use std::{
    collections::{BTreeMap, BTreeSet},
    time::{Duration, Instant},
};

use unone_engine::{ImageGroupPlanUpdate, ImageGroupReceipt, ImageGroupState};

use crate::{Package, sprite_resources::Budget};

type R<T> = Result<T, String>;

pub(crate) const PLAN_PATH: &str = "content/image-assets.json";
/// Time per frame spent on groups the game asked for; one member always loads.
const FRAME_BUDGET: Duration = Duration::from_millis(4);
/// Receipts one input frame may carry.
const MAX_RECEIPTS: usize = unone_engine::MAX_IMAGE_GROUPS;

/// Loaded bytes of one member, and whether it is a picture the plan's budget counts.
#[derive(Clone, Copy)]
struct Loaded {
    bytes: u64,
    picture: bool,
}

/// What came of asking for a picture.
pub(crate) enum Fetched {
    Ready(u64),
    OverBudget,
    /// Being decoded; ask again next frame.
    Later,
}

pub(crate) struct AssetGroups {
    members: BTreeMap<String, Vec<String>>,
    /// Members needed before the first frame; they stay loaded.
    startup: Vec<String>,
    /// Content path of every sound.
    sounds: BTreeMap<String, String>,
    budget: Budget,
    revision: Option<u64>,
    /// Held groups, each with why it failed.
    held: BTreeMap<String, Option<String>>,
    loaded: BTreeMap<String, Loaded>,
    released: BTreeSet<String>,
    sent: BTreeMap<String, ImageGroupReceipt>,
}

impl AssetGroups {
    pub(crate) fn new(package: &Package, assets: &[serde_json::Value], budget: Budget) -> R<Self> {
        #[derive(serde::Deserialize, Default)]
        struct Plan {
            groups: BTreeMap<String, Vec<String>>,
            /// A published Web plan lists sounds apart from pictures.
            #[serde(default)]
            sounds: BTreeMap<String, Vec<String>>,
            #[serde(default)]
            startup: Vec<String>,
        }
        let plan: Plan = match package.files.get(PLAN_PATH) {
            Some(bytes) => serde_json::from_slice(bytes).map_err(|e| format!("IMAGE_PRELOAD_PLAN_INVALID: {e}"))?,
            None => Plan::default(),
        };
        let mut members = plan.groups;
        for (name, ids) in plan.sounds {
            members.entry(name).or_default().extend(ids);
        }
        for ids in members.values_mut() {
            let mut seen = BTreeSet::new();
            ids.retain(|id| seen.insert(id.clone()));
        }
        let mut startup = Vec::new();
        for name in plan.startup {
            let ids = members.get(&name).ok_or_else(|| format!("IMAGE_PRELOAD_PLAN_INVALID: startup group '{name}' is not declared"))?;
            startup.extend(ids.iter().cloned());
        }
        let sounds = assets.iter().filter(|asset| asset["kind"] == "audio")
            .filter_map(|asset| Some((asset["id"].as_str()?.to_owned(), format!("content/{}", asset["source"].as_str()?))))
            .collect();
        Ok(Self {
            members, startup, sounds, budget, revision: None, held: BTreeMap::new(), loaded: BTreeMap::new(),
            released: BTreeSet::new(), sent: BTreeMap::new(),
        })
    }

    #[cfg(test)]
    pub(crate) fn none() -> Self {
        let package = Package { on_demand: None, code: Default::default(), digest: String::new(), files: BTreeMap::new() };
        Self::new(&package, &[], Budget::default()).unwrap()
    }

    pub(crate) fn revision(&self) -> Option<u64> {
        self.revision
    }

    /// The members of `name`: a group's, or the one texture a streamable ID names.
    fn members<'a>(&'a self, name: &'a String) -> &'a [String] {
        self.members.get(name).map_or(std::slice::from_ref(name), Vec::as_slice)
    }

    /// Take the game's latest requests.
    pub(crate) fn accept(&mut self, plan: ImageGroupPlanUpdate) {
        self.revision = Some(plan.revision);
        let Some(groups) = plan.groups else { return };
        let gone: Vec<_> = self.held.keys().filter(|name| !groups.contains_key(*name)).cloned().collect();
        for name in gone {
            self.held.remove(&name);
            self.released.insert(name);
        }
        for name in groups.into_keys() {
            if !self.held.contains_key(&name) || plan.retries.contains(&name) {
                self.released.remove(&name);
                self.sent.remove(&name);
                self.held.insert(name, None);
            }
        }
        self.drop_unheld();
    }

    /// Forget members no working group holds; the renderer then frees their textures.
    fn drop_unheld(&mut self) {
        let mut keep: BTreeSet<String> = self.startup.iter().cloned().collect();
        for (name, _) in self.held.iter().filter(|(_, error)| error.is_none()) {
            keep.extend(self.members(name).iter().cloned());
        }
        self.loaded.retain(|id, _| keep.contains(id));
    }

    /// The pictures the first frame needs that are not loaded.
    pub(crate) fn missing_at_start(&self) -> BTreeSet<String> {
        self.startup.iter().filter(|id| !self.loaded.contains_key(*id) && !self.sounds.contains_key(*id)).cloned().collect()
    }

    /// Load missing members. `picture` uploads one within the bytes left; its flag says the picture may come later.
    pub(crate) fn advance(&mut self, package: &Package, mut picture: impl FnMut(&str, u64, bool) -> R<Fetched>) -> R<()> {
        for id in self.startup.clone() {
            self.load(package, &id, |id, left| picture(id, left, false))?;
        }
        let started = Instant::now();
        for name in self.held.keys().cloned().collect::<Vec<_>>() {
            if self.held[&name].is_some() { continue; }
            for id in self.members(&name).to_vec() {
                match self.load(package, &id, |id, left| picture(id, left, true)) {
                    Ok(false) => continue,
                    Ok(true) if started.elapsed() < FRAME_BUDGET => continue,
                    Ok(true) => return Ok(()),
                    Err(error) => {
                        self.held.insert(name.clone(), Some(error));
                        self.drop_unheld();
                        break;
                    }
                }
            }
        }
        Ok(())
    }

    /// Whether `id` was loaded now, not before and not still on its way.
    fn load(&mut self, package: &Package, id: &str, mut picture: impl FnMut(&str, u64) -> R<Fetched>) -> R<bool> {
        if self.loaded.contains_key(id) { return Ok(false); }
        let loaded = if let Some(path) = self.sounds.get(id) {
            match package.get(path) {
                Err(error) if crate::package::is_arriving(&error) => return Ok(false),
                sound => Loaded { bytes: sound?.len() as u64, picture: false },
            }
        } else {
            let pictures = self.loaded.values().filter(|member| member.picture);
            let (count, used) = pictures.fold((0, 0), |(count, used), member| (count + 1, used + member.bytes));
            let fetched = if count < self.budget.max_entries { picture(id, self.budget.max_bytes.saturating_sub(used))? } else { Fetched::OverBudget };
            match fetched {
                Fetched::Ready(bytes) => Loaded { bytes, picture: true },
                Fetched::Later => return Ok(false),
                Fetched::OverBudget => return Err(format!("IMAGE_ASSET_GROUP_BUDGET: {id}")),
            }
        };
        self.loaded.insert(id.to_owned(), loaded);
        Ok(true)
    }

    /// Pictures that stay resident.
    pub(crate) fn pictures(&self) -> impl Iterator<Item = &String> {
        self.loaded.iter().filter(|(_, member)| member.picture).map(|(id, _)| id)
    }

    fn receipt(&self, name: &String, error: Option<&String>) -> ImageGroupReceipt {
        let ids = self.members(name);
        let ready: Vec<_> = if error.is_some() { Vec::new() } else { ids.iter().filter_map(|id| self.loaded.get(id)).collect() };
        let state = if error.is_some() { ImageGroupState::Error }
            else if ready.len() == ids.len() { ImageGroupState::Ready }
            else { ImageGroupState::Loading };
        ImageGroupReceipt {
            name: name.clone(), state, total: ids.len() as u32, ready: ready.len() as u32,
            bytes: ready.iter().map(|member| member.bytes).sum(),
            error: error.map(|text| crate::sprite_resources::bounded_error(text.clone())),
        }
    }

    /// The states that changed since the last call.
    pub(crate) fn receipts(&mut self) -> Vec<ImageGroupReceipt> {
        let mut changed = Vec::new();
        while changed.len() < MAX_RECEIPTS && let Some(name) = self.released.pop_first() {
            self.sent.remove(&name);
            let total = self.members(&name).len() as u32;
            changed.push(ImageGroupReceipt { name, state: ImageGroupState::Unloaded, total, ready: 0, bytes: 0, error: None });
        }
        for (name, error) in &self.held {
            if changed.len() >= MAX_RECEIPTS { break; }
            let receipt = self.receipt(name, error.as_ref());
            if self.sent.get(name) != Some(&receipt) { changed.push(receipt); }
        }
        for receipt in changed.iter().filter(|receipt| receipt.state != ImageGroupState::Unloaded) {
            self.sent.insert(receipt.name.clone(), receipt.clone());
        }
        changed
    }

    /// The runtime undid a tick, its receipts included: report every held group again.
    pub(crate) fn resend(&mut self) {
        self.sent.clear();
    }

    pub(crate) fn report(&self) -> serde_json::Value {
        serde_json::json!({"declared":self.members.len(),"held":self.held.len(),"failed":self.held.values().flatten().count(),
            "loaded_members":self.loaded.len(),"loaded_picture_bytes":self.loaded.values().filter(|m| m.picture).map(|m| m.bytes).sum::<u64>()})
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use unone_engine::ImageGroupRequest::Load;

    fn package() -> Package {
        let plan = json!({"version":1,"groups":{"town":["tree","bell"],"cave":["bat","tree"],"menu":["logo"]},"startup":["menu"]});
        Package { on_demand: None, code: Default::default(), digest: String::new(), files: BTreeMap::from([
            (PLAN_PATH.to_owned(), serde_json::to_vec(&plan).unwrap()), ("content/bell.mp3".to_owned(), vec![0; 5]),
        ]) }
    }
    fn groups(package: &Package, budget: Budget) -> AssetGroups {
        let assets = [json!({"id":"bell","kind":"audio","source":"bell.mp3"}), json!({"id":"tree","kind":"texture2d","source":"tree.png"})];
        AssetGroups::new(package, &assets, budget).unwrap()
    }
    fn plan(revision: u64, names: &[&str], retries: &[&str]) -> ImageGroupPlanUpdate {
        ImageGroupPlanUpdate {
            revision, groups: Some(names.iter().map(|name| ((*name).to_owned(), Load)).collect()),
            fetch: vec![], retries: retries.iter().map(|name| (*name).to_owned()).collect(),
        }
    }
    /// Frames until nothing is missing, with what was uploaded.
    fn settle(groups: &mut AssetGroups, package: &Package) -> Vec<String> {
        let mut uploads = Vec::new();
        for _ in 0..8 {
            groups.advance(package, |id, left, _| {
                uploads.push(id.to_owned());
                Ok(if left >= 16 { Fetched::Ready(16) } else { Fetched::OverBudget })
            }).unwrap();
        }
        uploads
    }

    #[test]
    fn one_group_holds_pictures_and_sounds_and_shares_members() {
        let package = package();
        let mut groups = groups(&package, Budget::default());
        assert_eq!(settle(&mut groups, &package), ["logo"], "startup members load before anything asks");
        groups.accept(plan(1, &["town"], &[]));
        assert_eq!(groups.receipts()[0].state, ImageGroupState::Loading);
        assert_eq!(settle(&mut groups, &package), ["tree"]);
        let town = groups.receipts().remove(0);
        assert_eq!((town.state, town.total, town.ready, town.bytes), (ImageGroupState::Ready, 2, 2, 21));
        assert!(groups.receipts().is_empty(), "an unchanged state is reported once");
        groups.accept(plan(2, &["cave"], &[]));
        assert_eq!(settle(&mut groups, &package), ["bat"], "a shared picture is not loaded again");
        let states: Vec<_> = groups.receipts().into_iter().map(|r| (r.name, r.state)).collect();
        assert_eq!(states, [("town".to_owned(), ImageGroupState::Unloaded), ("cave".to_owned(), ImageGroupState::Ready)]);
        groups.accept(plan(3, &[], &[]));
        assert_eq!(groups.pictures().collect::<Vec<_>>(), ["logo"]);
        groups.resend();
        assert_eq!(groups.receipts().len(), 1, "only the release is left to say");
    }

    #[test]
    fn a_picture_on_its_way_holds_up_neither_the_others_nor_the_group_for_good() {
        let package = package();
        let mut groups = groups(&package, Budget::default());
        groups.accept(plan(1, &["cave"], &[]));
        let mut asked = Vec::new();
        for frame in 0..3 {
            groups.advance(&package, |id, _, soon| {
                asked.push(id.to_owned());
                assert_eq!(soon, id != "logo", "only startup members are loaded at once");
                Ok(if id == "bat" && frame < 2 { Fetched::Later } else { Fetched::Ready(16) })
            }).unwrap();
        }
        assert_eq!(asked, ["logo", "bat", "tree", "bat", "bat"]);
        assert_eq!(groups.receipts()[0].state, ImageGroupState::Ready);
    }

    #[test]
    fn a_group_over_the_budget_fails_alone_and_can_be_retried() {
        let package = package();
        let mut groups = groups(&package, Budget { max_bytes: 32, max_entries: 8 });
        groups.accept(plan(1, &["cave", "town"], &[]));
        settle(&mut groups, &package);
        let rows = groups.receipts();
        assert_eq!((rows[0].name.as_str(), rows[0].state), ("cave", ImageGroupState::Error));
        assert!(rows[0].error.as_ref().unwrap().contains("IMAGE_ASSET_GROUP_BUDGET"));
        assert_eq!((rows[1].name.as_str(), rows[1].state), ("town", ImageGroupState::Ready));
        unone_engine::PresentationResourceInput { image_groups: rows, ..Default::default() }.validate().unwrap();
        groups.accept(plan(2, &["cave"], &["cave"]));
        groups.budget.max_bytes = 64;
        settle(&mut groups, &package);
        assert_eq!(groups.receipts().last().unwrap().state, ImageGroupState::Ready);
    }
}
