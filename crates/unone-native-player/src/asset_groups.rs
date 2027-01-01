//! The picture and sound groups a game asks this host to hold (`api.assets.groups`).
//!
//! `content/image-assets.json` says what is in each group. The renderer loads a
//! few members per frame, keeps held pictures resident and reports each group's
//! state back as recorded input. A picture that is in no held group still loads
//! the first time something draws with it, and a sound the first time it plays.
//!
//! The plan's budget limits what is got ready ahead. A group the game needs now is loaded whatever the budget says, and
//! groups got ready ahead give way to it: a page that waits for a picture that is refused would wait for good.
use std::{
    collections::{BTreeMap, BTreeSet},
    time::{Duration, Instant},
};

use unone_engine::{ImageGroupPlanUpdate, ImageGroupReceipt, ImageGroupRequest, ImageGroupState};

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

/// What the game asked of a group, and why it could not be had.
struct Hold {
    needed: bool,
    error: Option<String>,
}

pub(crate) struct AssetGroups {
    members: BTreeMap<String, Vec<String>>,
    /// Members needed before the first frame; they stay loaded.
    startup: Vec<String>,
    /// Content path of every sound.
    sounds: BTreeMap<String, String>,
    budget: Budget,
    revision: Option<u64>,
    held: BTreeMap<String, Hold>,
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
        for (name, request) in groups {
            let needed = request == ImageGroupRequest::Load;
            match self.held.get_mut(&name) {
                // what had no room while it could wait is asked for anew once it cannot
                Some(hold) if !plan.retries.contains(&name) && (hold.error.is_none() || hold.needed || !needed) => hold.needed = needed,
                _ => {
                    self.released.remove(&name);
                    self.sent.remove(&name);
                    self.held.insert(name, Hold { needed, error: None });
                }
            }
        }
        self.drop_unheld();
    }

    /// Forget members no working group holds; the renderer then frees their textures.
    fn drop_unheld(&mut self) {
        let mut keep: BTreeSet<String> = self.startup.iter().cloned().collect();
        for (name, _) in self.held.iter().filter(|(_, hold)| hold.error.is_none()) {
            keep.extend(self.members(name).iter().cloned());
        }
        self.loaded.retain(|id, _| keep.contains(id));
    }

    /// The pictures the first frame needs that are not loaded.
    pub(crate) fn missing_at_start(&self) -> BTreeSet<String> {
        self.startup.iter().filter(|id| !self.loaded.contains_key(*id) && !self.sounds.contains_key(*id)).cloned().collect()
    }

    /// How many pictures are loaded, and their bytes.
    fn used(&self) -> (usize, u64) {
        self.loaded.values().filter(|member| member.picture).fold((0, 0), |(count, bytes), member| (count + 1, bytes + member.bytes))
    }

    fn over_budget(&self) -> bool {
        let (count, bytes) = self.used();
        count > self.budget.max_entries || bytes > self.budget.max_bytes
    }

    /// Let go of groups got ready ahead until what is needed fits.
    fn give_way(&mut self) {
        while self.over_budget() && let Some((name, hold)) = self.held.iter_mut().find(|(_, hold)| !hold.needed && hold.error.is_none()) {
            hold.error = Some(format!("IMAGE_ASSET_GROUP_BUDGET: {name} gave way"));
            self.drop_unheld();
        }
    }

    /// The system is short of memory: what was got ready ahead goes, and is loaded once it is needed. Returns its bytes.
    pub(crate) fn let_go(&mut self) -> u64 {
        let (_, before) = self.used();
        for (name, hold) in self.held.iter_mut().filter(|(_, hold)| !hold.needed && hold.error.is_none()) {
            hold.error = Some(format!("IMAGE_ASSET_GROUP_MEMORY: {name} was let go, the system is short of memory"));
        }
        self.drop_unheld();
        before - self.used().1
    }

    /// Load missing members, those of needed groups first. `picture` uploads one within the bytes left; its flag says the
    /// picture may come later.
    pub(crate) fn advance(&mut self, package: &Package, mut picture: impl FnMut(&str, u64, bool) -> R<Fetched>) -> R<()> {
        for id in self.startup.clone() {
            self.load(package, &id, true, |id, left| picture(id, left, false))?;
        }
        let started = Instant::now();
        let mut names: Vec<(bool, String)> = self.held.iter().map(|(name, hold)| (!hold.needed, name.clone())).collect();
        names.sort();
        for (ahead, name) in names {
            if self.held[&name].error.is_some() { continue; }
            for id in self.members(&name).to_vec() {
                let loaded = self.load(package, &id, !ahead, |id, left| picture(id, left, true));
                if !ahead { self.give_way(); }
                match loaded {
                    Ok(false) => continue,
                    Ok(true) if started.elapsed() < FRAME_BUDGET => continue,
                    Ok(true) => return Ok(()),
                    Err(error) => {
                        self.held.insert(name.clone(), Hold { needed: !ahead, error: Some(error) });
                        self.drop_unheld();
                        break;
                    }
                }
            }
        }
        Ok(())
    }

    /// Whether `id` was loaded now, not before and not still on its way.
    fn load(&mut self, package: &Package, id: &str, needed: bool, mut picture: impl FnMut(&str, u64) -> R<Fetched>) -> R<bool> {
        if self.loaded.contains_key(id) { return Ok(false); }
        let loaded = if let Some(path) = self.sounds.get(id) {
            match package.get(path) {
                Err(error) if crate::package::is_arriving(&error) => return Ok(false),
                sound => Loaded { bytes: sound?.len() as u64, picture: false },
            }
        } else {
            let (count, used) = self.used();
            let left = if needed { u64::MAX } else { self.budget.max_bytes.saturating_sub(used) };
            match if needed || count < self.budget.max_entries { picture(id, left)? } else { Fetched::OverBudget } {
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
        for (name, hold) in &self.held {
            if changed.len() >= MAX_RECEIPTS { break; }
            let receipt = self.receipt(name, hold.error.as_ref());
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
        let (_, bytes) = self.used();
        serde_json::json!({"declared":self.members.len(),"held":self.held.len(),"failed":self.held.values().filter(|hold| hold.error.is_some()).count(),
            "loaded_members":self.loaded.len(),"loaded_picture_bytes":bytes,"over_budget_bytes":bytes.saturating_sub(self.budget.max_bytes)})
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use unone_engine::ImageGroupRequest::{Load, Preload};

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
        asked(revision, names, &[], retries)
    }
    fn asked(revision: u64, needed: &[&str], ahead: &[&str], retries: &[&str]) -> ImageGroupPlanUpdate {
        let named = |names: &[&str], request| names.iter().map(|name| ((*name).to_owned(), request)).collect::<Vec<_>>();
        ImageGroupPlanUpdate {
            revision, groups: Some(named(needed, Load).into_iter().chain(named(ahead, Preload)).collect()),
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
    fn a_group_got_ready_ahead_over_the_budget_fails_alone_and_can_be_retried() {
        let package = package();
        let mut groups = groups(&package, Budget { max_bytes: 32, max_entries: 8 });
        groups.accept(asked(1, &[], &["cave", "town"], &[]));
        settle(&mut groups, &package);
        let rows = groups.receipts();
        assert_eq!((rows[0].name.as_str(), rows[0].state), ("cave", ImageGroupState::Error));
        assert!(rows[0].error.as_ref().unwrap().contains("IMAGE_ASSET_GROUP_BUDGET"));
        assert_eq!((rows[1].name.as_str(), rows[1].state), ("town", ImageGroupState::Ready));
        unone_engine::PresentationResourceInput { image_groups: rows, ..Default::default() }.validate().unwrap();
        groups.accept(asked(2, &[], &["cave"], &["cave"]));
        groups.budget.max_bytes = 64;
        settle(&mut groups, &package);
        assert_eq!(groups.receipts().last().unwrap().state, ImageGroupState::Ready);
    }

    #[test]
    fn what_is_needed_is_loaded_over_the_budget_and_what_was_got_ready_ahead_gives_way() {
        let package = package();
        let state = |groups: &AssetGroups, name: &str| groups.receipt(&name.to_owned(), groups.held[name].error.as_ref()).state;
        let mut groups = groups(&package, Budget { max_bytes: 48, max_entries: 8 });
        groups.accept(asked(1, &[], &["cave"], &[]));
        settle(&mut groups, &package);
        assert_eq!(state(&groups, "cave"), ImageGroupState::Ready, "the menu and the cave fit: 48 bytes");
        groups.budget.max_bytes = 32;
        groups.accept(asked(2, &["town"], &["cave"], &[]));
        settle(&mut groups, &package);
        assert_eq!((state(&groups, "town"), state(&groups, "cave")), (ImageGroupState::Ready, ImageGroupState::Error));
        assert_eq!(groups.used(), (2, 32), "the bat is gone, the tree of both stays");
        groups.accept(asked(3, &["town", "cave"], &[], &[]));
        settle(&mut groups, &package);
        assert_eq!(state(&groups, "cave"), ImageGroupState::Ready, "needed now: asked for anew without a retry");
        assert_eq!(groups.report()["over_budget_bytes"], 16);
    }

    #[test]
    fn when_memory_is_short_only_what_is_needed_stays() {
        let package = package();
        let mut groups = groups(&package, Budget { max_bytes: 512, max_entries: 8 });
        groups.accept(asked(1, &["town"], &["cave"], &[]));
        settle(&mut groups, &package);
        assert_eq!(groups.let_go(), 16, "the bat; the tree stands in the town too");
        settle(&mut groups, &package);
        assert_eq!(groups.pictures().collect::<Vec<_>>(), ["logo", "tree"], "the town and the menu");
        let cave = groups.receipts().into_iter().find(|row| row.name == "cave").unwrap();
        assert!(cave.error.unwrap().contains("IMAGE_ASSET_GROUP_MEMORY"));
        groups.accept(asked(2, &["cave"], &[], &[]));
        settle(&mut groups, &package);
        assert_eq!(groups.receipts().last().unwrap().state, ImageGroupState::Ready);
    }
}
