//! A dev-only validation harness for the protected-properties list.
//!
//! Roblox publishes no machine-readable property default, so Rovue keeps a
//! *capture* (`defaults.json`) written by a producer that can see a real
//! instance. A value that matches the capture is omitted from a sync, which is
//! only safe when Studio agrees the value is the default. Some properties are
//! written by Studio even when they hold the default value; those must be in
//! the protected list ([`rovue_core::reflection::ReflectionEngine`]'s
//! `protected_properties`).
//!
//! `rovue-dev` reproduces `rbx_reflector`'s "defaults place" procedure to find
//! those properties against the Studio build a project actually uses:
//!
//! 1. [`gen_place`] writes an empty place with one instance per creatable
//!    class (the same filter `ReflectionEngine::get_creatable_classes` uses).
//! 2. A human opens that place in Studio and resaves it, so the engine fills
//!    in every property it insists on serializing.
//! 3. [`diff`] decodes the resaved place, compares what Studio wrote against
//!    the capture, and reports divergences to feed the protected list.
//!
//! The harness is intentionally manual: it is a per-Studio-update audit, not
//! something CI can run (CI has no Studio). See `docs/defaults-validation.md`.

pub mod convert;
pub mod diff;
pub mod gen_place;
