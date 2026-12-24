//! Lecture tolérante des propriétés D-Bus : une propriété absente ou inattendue vaut « inconnue ».

use std::collections::HashMap;
use std::ffi::OsString;
use std::os::unix::ffi::OsStringExt;
use std::path::PathBuf;

use zbus::{OwnedVariant, Variant};

/// Propriétés d'une interface, ou dictionnaire d'attributs renvoyé par une méthode.
#[derive(Clone, Copy)]
pub struct Props<'a>(&'a HashMap<String, OwnedVariant>);

impl<'a> Props<'a> {
    pub fn new(map: &'a HashMap<String, OwnedVariant>) -> Self {
        Self(map)
    }

    fn get(&self, name: &str) -> Option<&'a Variant<'static>> {
        self.0.get(name).map(|value| &**value)
    }

    pub fn flag(&self, name: &str) -> bool {
        matches!(self.get(name), Some(Variant::Bool(true)))
    }

    /// Chaîne non vide.
    pub fn text(&self, name: &str) -> Option<String> {
        match self.get(name)? {
            Variant::Str(text) => Some(text.trim().to_string()).filter(|text| !text.is_empty()),
            _ => None,
        }
    }

    /// Chemin d'objet, `/` signifiant « aucun ».
    pub fn object(&self, name: &str) -> Option<String> {
        match self.get(name)? {
            Variant::ObjectPath(path) => Some(path.as_str().to_string()).filter(|path| path != "/"),
            _ => None,
        }
    }

    /// Entier positif, quel que soit son type D-Bus.
    pub fn unsigned(&self, name: &str) -> Option<u64> {
        match *self.get(name)? {
            Variant::U8(value) => Some(value.into()),
            Variant::U16(value) => Some(value.into()),
            Variant::U32(value) => Some(value.into()),
            Variant::U64(value) => Some(value),
            Variant::I16(value) => value.try_into().ok(),
            Variant::I32(value) => value.try_into().ok(),
            Variant::I64(value) => value.try_into().ok(),
            _ => None,
        }
    }

    pub fn signed(&self, name: &str) -> Option<i64> {
        match *self.get(name)? {
            Variant::I32(value) => Some(value.into()),
            Variant::I64(value) => Some(value),
            _ => None,
        }
    }

    /// Température publiée en kelvins, 0 signifiant « inconnue ».
    pub fn celsius(&self, name: &str) -> Option<f64> {
        let kelvin = match *self.get(name)? {
            Variant::F64(value) => value,
            Variant::U16(value) => value.into(),
            _ => return None,
        };
        (kelvin > 0.0).then_some(kelvin - 273.15)
    }

    pub fn path(&self, name: &str) -> Option<PathBuf> {
        byte_path(self.get(name)?)
    }

    pub fn paths(&self, name: &str) -> Vec<PathBuf> {
        match self.get(name) {
            Some(Variant::Array(items)) => items.iter().filter_map(byte_path).collect(),
            _ => Vec::new(),
        }
    }

    pub fn texts(&self, name: &str) -> Vec<String> {
        let Some(Variant::Array(items)) = self.get(name) else {
            return Vec::new();
        };
        items
            .iter()
            .filter_map(|item| match item {
                Variant::Str(text) => Some(text.to_string()),
                _ => None,
            })
            .collect()
    }
}

/// UDisks2 publie les chemins en octets terminés par un zéro, car ils peuvent ne pas être en UTF-8.
fn byte_path(value: &Variant<'_>) -> Option<PathBuf> {
    let Variant::Array(items) = value else {
        return None;
    };
    let bytes: Vec<u8> = items
        .iter()
        .map_while(|item| match item {
            Variant::U8(byte) if *byte != 0 => Some(*byte),
            _ => None,
        })
        .collect();
    (!bytes.is_empty()).then(|| PathBuf::from(OsString::from_vec(bytes)))
}
