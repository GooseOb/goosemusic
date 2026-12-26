//! Persistence identity of the listening history aggregate.

use crate::{application::ports::JsonStore, domain::listening::ListeningHistory};

impl JsonStore for ListeningHistory {
    const FILE: &'static str = "listening_history.json";
    const LOCATION: super::StoreLocation = super::StoreLocation::Data;

    fn after_load(&mut self) {
        self.normalize_loaded();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::{
        library::Track,
        listening::{PlayRecord, DEFAULT_MAX_RECORDS},
    };

    #[test]
    fn loading_orders_legacy_newest_first_history_and_caps_it() {
        let mut history = ListeningHistory::default();
        history.records = (0..DEFAULT_MAX_RECORDS as u64 + 3)
            .rev()
            .map(|i| PlayRecord::from_track(&Track::default(), i))
            .collect();

        history.after_load();
        assert_eq!(history.records.len(), DEFAULT_MAX_RECORDS + 3);
        assert!(history
            .records
            .windows(2)
            .all(|pair| pair[0].started_at <= pair[1].started_at));

        history.trim_to(DEFAULT_MAX_RECORDS);
        assert_eq!(history.records.len(), DEFAULT_MAX_RECORDS);
        assert_eq!(history.records.first().unwrap().started_at, 3);
        assert_eq!(
            history.records.last().unwrap().started_at,
            DEFAULT_MAX_RECORDS as u64 + 2
        );
    }
}
