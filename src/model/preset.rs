//! What a person has put together for an avatar, to wear it again. Saved with the
//! settings.

use serde::{Deserialize, Serialize};

use super::automation::those_that_fit;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Preset {
    pub id: u64,
    pub name: String,
    #[serde(deserialize_with = "those_that_fit")]
    pub items: Vec<ItemId>,
}

/// Something at Roblox that an avatar can wear.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ItemId {
    Asset(u64),
    /// Several assets that only come together, like a pair of shoes.
    Bundle(u64),
}

impl ItemId {
    pub fn number(self) -> u64 {
        match self {
            ItemId::Asset(id) | ItemId::Bundle(id) => id,
        }
    }

    /// What Roblox calls it in its addresses.
    pub fn kind(self) -> &'static str {
        match self {
            ItemId::Asset(_) => "Asset",
            ItemId::Bundle(_) => "Bundle",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Settings;
    use serde_json::json;

    #[test]
    fn a_preset_is_read_as_it_was_saved() {
        let settings = Settings {
            presets: vec![Preset {
                id: 1,
                name: "Street".into(),
                items: vec![ItemId::Bundle(126), ItemId::Asset(607785314)],
            }],
            ..Settings::default()
        };
        let saved = serde_json::to_value(&settings).unwrap();
        let expected = json!([{
            "id": 1,
            "name": "Street",
            "items": [{"bundle": 126}, {"asset": 607785314}],
        }]);
        assert_eq!(saved["presets"], expected);
        assert_eq!(serde_json::from_value::<Settings>(saved).unwrap(), settings);
    }

    #[test]
    fn what_cant_be_read_is_left_out() {
        let read = |presets| {
            let settings = json!({"rejoin": true, "presets": presets});
            let settings: Settings = serde_json::from_value(settings).unwrap();
            assert!(settings.rejoin);
            settings.presets
        };
        assert!(read(json!("none")).is_empty());
        let presets = read(json!([7, {"id": 2, "items": [{"hat": 1}, {"asset": 5}, 3]}]));
        assert_eq!(presets.len(), 1);
        assert_eq!(presets[0].items, [ItemId::Asset(5)]);
    }
}
