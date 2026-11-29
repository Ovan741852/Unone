//! Which observations the host reads. Native runs, tests, replays and digested
//! publications read every observation. The official Web player may declare
//! only the keys its page reads, so a game can skip building the rest.
use std::{cell::RefCell, collections::BTreeSet, sync::Arc};

/// The keys a host reads, shared with the publisher that filters by them.
pub type ObservationKeys = Arc<BTreeSet<Arc<str>>>;

thread_local! {
    static HOST_OBSERVATION_KEYS: RefCell<Option<ObservationKeys>> = const { RefCell::new(None) };
}

/// `None`, the default, means the host reads every observation. `Some` names the
/// only keys it reads. A hint for skipping observation work, never for rules.
pub fn set_host_observation_keys(keys: Option<BTreeSet<String>>) {
    let keys = keys.map(|keys| Arc::new(keys.into_iter().map(Arc::<str>::from).collect()));
    HOST_OBSERVATION_KEYS.with(|value| *value.borrow_mut() = keys);
}

/// The keys the host declared, or `None` when it reads every observation.
pub fn host_observation_keys() -> Option<ObservationKeys> {
    HOST_OBSERVATION_KEYS.with(|value| value.borrow().clone())
}

/// `api.observation.wanted`: without a key, whether the host reads every
/// observation; with a key, whether it reads that one.
pub(crate) fn wanted(key: Option<&str>) -> bool {
    HOST_OBSERVATION_KEYS.with(|value| match (&*value.borrow(), key) {
        (None, _) => true,
        (Some(_), None) => false,
        (Some(keys), Some(key)) => keys.contains(key),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn every_observation_is_wanted_until_a_host_names_its_keys() {
        assert!(wanted(None) && wanted(Some("screen")));
        set_host_observation_keys(Some(["screen".to_string(), "ui_window".to_string()].into()));
        assert!(!wanted(None));
        assert!(wanted(Some("screen")) && wanted(Some("ui_window")));
        assert!(!wanted(Some("sandbox_census")));
        assert_eq!(host_observation_keys().unwrap().len(), 2);
        set_host_observation_keys(None);
        assert!(wanted(None) && wanted(Some("sandbox_census")));
        assert!(host_observation_keys().is_none());
    }
}
