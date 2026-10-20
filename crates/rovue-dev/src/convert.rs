//! Value conversion and comparison shared by `rovue-dev diff`.
//!
//! Studio's resaved place decodes to rbx-dom [`Variant`]s, while our capture
//! (`defaults.json`) stores values in the sync-payload JSON shape. Both sides
//! have to meet in one representation before a divergence can be claimed, so a
//! `Variant` becomes JSON through the very parser the reflection engine already
//! uses for its own database defaults
//! (`rovue_core::reflection::parse_variant_debug_to_json_with_enum`). That is
//! the same conversion `parse_variant_debug_to_json` applies when a capture and
//! a database default are compared, so a match here means the same thing a
//! match means at runtime.

use rbx_dom_weak::types::Variant;
use rbx_reflection::{DataType, ReflectionDatabase};
use rovue_core::reflection::parse_variant_debug_to_json_with_enum;
use serde_json::Value;

/// The name of the rbx-dom type when a property is *structural* rather than a
/// fresh instance's value, or `None` when the type can be compared.
///
/// The sync payload never carries these as a default: references, shared and
/// binary strings, attributes, tags and the identity types below describe
/// structure. Studio may still write them, so they are counted as
/// "uncomparable" instead of being silently ignored.
pub fn uncomparable_kind(variant: &Variant) -> Option<&'static str> {
    Some(match variant {
        Variant::Ref(_) => "Ref",
        Variant::SharedString(_) => "SharedString",
        Variant::BinaryString(_) => "BinaryString",
        Variant::Attributes(_) => "Attributes",
        Variant::Tags(_) => "Tags",
        Variant::UniqueId(_) => "UniqueId",
        Variant::MaterialColors(_) => "MaterialColors",
        Variant::SecurityCapabilities(_) => "SecurityCapabilities",
        _ => return None,
    })
}

/// Converts one decoded rbx-dom `Variant` (the place tree) to the capture's
/// JSON shape, or `None` when the type is structural (see
/// [`uncomparable_kind`]).
///
/// `enum_name` is the property's enum (for example `"Material"`), so an
/// `Enum` value is reported as the item name a capture would hold
/// (`"Plastic"`) instead of its ordinal (`256`).
pub fn variant_to_json(variant: &Variant, enum_name: Option<&str>) -> Option<Value> {
    if uncomparable_kind(variant).is_some() {
        return None;
    }
    Some(debug_to_json(variant, enum_name))
}

/// Converts any rbx-dom/Roblox value to the capture's JSON shape through its
/// `Debug` rendering.
///
/// The reflection database ships a second, incompatible `rbx_types::Variant`
/// (the rbx-dom release used for place files and the database's own value type
/// are different crates here), so the database's defaults are converted by the
/// one thing both types share — `Debug` — exactly as the runtime's audit does.
pub fn debug_to_json(variant: &impl std::fmt::Debug, enum_name: Option<&str>) -> Value {
    parse_variant_debug_to_json_with_enum(variant, enum_name)
}

/// The enum a property belongs to, walking the superclass chain, or `None`
/// when the property is not an enum on any class in the chain.
pub fn enum_name_for(
    db: &ReflectionDatabase<'_>,
    class_name: &str,
    property_name: &str,
) -> Option<String> {
    let mut current = Some(class_name);
    while let Some(name) = current {
        let descriptor = db.classes.get(name)?;
        if let Some(property) = descriptor.properties.get(property_name) {
            if let DataType::Enum(enum_name) = &property.data_type {
                return Some(enum_name.to_string());
            }
            return None;
        }
        current = descriptor.superclass;
    }
    None
}

/// Numeric-aware equality, mirroring
/// `rovue_core::reflection::default_values_equal` (which is `pub(crate)` and
/// therefore not reachable from this dev crate).
///
/// JSON spells `1` and `1.0` differently while the engine stores both as the
/// same number; every divergence and conflict comparison goes through here so
/// the harness cannot disagree with the runtime about what "the same value"
/// means.
pub fn values_equal(left: &Value, right: &Value) -> bool {
    match (left, right) {
        (Value::Number(left), Value::Number(right)) => match (left.as_f64(), right.as_f64()) {
            (Some(left), Some(right)) => left == right,
            _ => left == right,
        },
        _ => left == right,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rbx_dom_weak::types::Ref;

    #[test]
    fn numbers_compare_across_json_spellings() {
        assert!(values_equal(&serde_json::json!(1), &serde_json::json!(1.0)));
        assert!(!values_equal(&serde_json::json!(1), &serde_json::json!(2)));
        assert!(values_equal(
            &serde_json::json!("Plastic"),
            &serde_json::json!("Plastic")
        ));
    }

    #[test]
    fn structural_variants_are_uncomparable() {
        let reference = Variant::Ref(Ref::new());
        assert_eq!(uncomparable_kind(&reference), Some("Ref"));
        assert!(variant_to_json(&reference, None).is_none());
        assert!(variant_to_json(&Variant::Bool(true), None).is_some());
    }
}
