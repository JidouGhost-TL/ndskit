//! Field maps: the data files that bind a family codec to one program's layout.
//!
//! ```json
//! {
//!   "schema": "ndskit.save-map/1",
//!   "family": "slot-records",
//!   "device": {"type": "EEPROM_64KBITS", "bytes": 8192},
//!   "layout": { ...family parameters... },
//!   "fields": [
//!     {"path": "options.volume", "region": "slot:*", "offset": "0x40", "type": "u8",
//!      "meaning": "...", "evidence": "..."}
//!   ],
//!   "provenance": { ...free-form, ignored by the codec... }
//! }
//! ```
//!
//! The `layout` object is documented on each family's `Layout` type in
//! [`crate::family`]. Offsets may be JSON numbers or `0x` strings throughout.
#[allow(unused_imports)]
use crate::prelude::*;

use formatkit_core::{Error, Result};
use serde_json::{json, Value as Json};

use crate::field::{json_usize, FieldDef};
use crate::Family;

/// The schema tag maps carry.
pub const SCHEMA: &str = "ndskit.save-map/1";

#[derive(Debug, Clone, PartialEq)]
pub struct FieldMap {
    pub family: Family,
    /// Backup device class label (`EEPROM_64KBITS`, `FLASH_2MBITS`, ...), if given.
    pub device_type: Option<String>,
    /// Size of the backup device image in bytes, if given; detection requires it.
    pub device_bytes: Option<usize>,
    pub layout: Json,
    pub fields: Vec<FieldDef>,
    pub provenance: Json,
}

impl FieldMap {
    pub fn from_json_str(text: &str) -> Result<Self> {
        let v: Json =
            serde_json::from_str(text).map_err(|e| Error::Malformed(format!("field map: {e}")))?;
        Self::from_json(&v)
    }

    pub fn from_json(v: &Json) -> Result<Self> {
        match v.get("schema").and_then(Json::as_str) {
            Some(SCHEMA) => {}
            other => {
                return Err(Error::Malformed(format!(
                    "field map schema {other:?}, expected {SCHEMA:?}"
                )))
            }
        }
        let family = Family::from_name(
            v.get("family")
                .and_then(Json::as_str)
                .ok_or_else(|| Error::Malformed("field map without family".into()))?,
        )?;
        let device = v.get("device");
        let layout = v
            .get("layout")
            .cloned()
            .ok_or_else(|| Error::Malformed("field map without layout".into()))?;
        let mut fields = Vec::new();
        for f in v
            .get("fields")
            .and_then(Json::as_array)
            .map(Vec::as_slice)
            .unwrap_or_default()
        {
            let f = FieldDef::from_json(f)?;
            if fields.iter().any(|g: &FieldDef| g.path == f.path) {
                return Err(Error::Malformed(format!("duplicate field {:?}", f.path)));
            }
            fields.push(f);
        }
        Ok(Self {
            family,
            device_type: device
                .and_then(|d| d.get("type"))
                .and_then(Json::as_str)
                .map(str::to_string),
            device_bytes: json_usize(device.and_then(|d| d.get("bytes"))),
            layout,
            fields,
            provenance: v.get("provenance").cloned().unwrap_or(Json::Null),
        })
    }

    pub fn to_json(&self) -> Json {
        let mut v = json!({
            "schema": SCHEMA,
            "family": self.family.name(),
            "layout": self.layout,
            "fields": self.fields.iter().map(FieldDef::to_json).collect::<Vec<_>>(),
        });
        if self.device_type.is_some() || self.device_bytes.is_some() {
            v["device"] = json!({"type": self.device_type, "bytes": self.device_bytes});
        }
        if !self.provenance.is_null() {
            v["provenance"] = self.provenance.clone();
        }
        v
    }

    /// Open the codec this map describes.
    pub fn open(&self) -> Result<Box<dyn crate::SaveFormat>> {
        crate::open(self)
    }
}
