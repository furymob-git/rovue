//! `rovue build` must carry a node's attributes and tags into the output.
//!
//! They are real rbx-dom properties (`Attributes`, `Tags`), and both the XML
//! and binary writers serialize them, so a build that ignores them loses data
//! silently. This test reads the built file back and asserts they survived.

use rbx_dom_weak::types::{Ref, Variant};
use rbx_dom_weak::WeakDom;
use rovue_core::builder::ProjectBuilder;
use std::path::Path;

fn write(path: &Path, contents: &str) {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).expect("parent directory");
    }
    std::fs::write(path, contents).expect("file written");
}

/// The project every case builds: one `Part` with an attribute of each scalar
/// type and two tags.
fn project() -> tempfile::TempDir {
    let temp = tempfile::tempdir().expect("temp dir");
    write(
        &temp.path().join("src/Thing/meta.yaml"),
        "ClassName: Part\nProperties:\n  Anchored: true\nAttributes:\n  Kind: core\n  Weight: 1.5\n  Enabled: true\nTags:\n  - Legacy\n  - Valuable\n",
    );
    temp
}

fn find_named(dom: &WeakDom, referent: Ref, name: &str) -> Option<Ref> {
    let instance = dom.get_by_ref(referent)?;
    if instance.name == name {
        return Some(referent);
    }
    for child in instance.children() {
        if let Some(found) = find_named(dom, *child, name) {
            return Some(found);
        }
    }
    None
}

fn assert_thing_intact(dom: &WeakDom) {
    let thing_ref = find_named(dom, dom.root_ref(), "Thing").expect("the built instance");
    let thing = dom.get_by_ref(thing_ref).expect("instance");
    assert_eq!(thing.class, "Part");

    match thing.properties.get(&rbx_dom_weak::ustr("Tags")) {
        Some(Variant::Tags(tags)) => {
            let names: Vec<&str> = tags.iter().collect();
            assert_eq!(
                names,
                vec!["Legacy", "Valuable"],
                "tags must survive a build"
            );
        }
        other => panic!("expected Tags, got {other:?}"),
    }

    match thing.properties.get(&rbx_dom_weak::ustr("Attributes")) {
        Some(Variant::Attributes(attributes)) => {
            // The rbx-dom readers normalize strings to `BinaryString`, so accept
            // either representation of a string attribute.
            let kind_bytes: Vec<u8> = match attributes.get("Kind") {
                Some(Variant::String(s)) => s.clone().into_bytes(),
                Some(Variant::BinaryString(s)) => s.clone().into(),
                other => panic!("expected a string attribute, got {other:?}"),
            };
            assert_eq!(kind_bytes, b"core");
            assert_eq!(attributes.get("Weight"), Some(&Variant::Float64(1.5)));
            assert_eq!(attributes.get("Enabled"), Some(&Variant::Bool(true)));
        }
        other => panic!("expected Attributes, got {other:?}"),
    }
}

#[test]
fn xml_build_preserves_attributes_and_tags() {
    let temp = project();
    let output = temp.path().join("out/model.rbxmx");
    ProjectBuilder::build(&temp.path().join("src"), &output, false, true).expect("build");

    let dom = rbx_xml::from_reader_default(std::fs::File::open(&output).expect("open"))
        .expect("read back");
    assert_thing_intact(&dom);
}

#[test]
fn binary_build_preserves_attributes_and_tags() {
    let temp = project();
    let output = temp.path().join("out/model.rbxm");
    ProjectBuilder::build(&temp.path().join("src"), &output, false, false).expect("build");

    let dom =
        rbx_binary::from_reader(std::fs::File::open(&output).expect("open")).expect("read back");
    assert_thing_intact(&dom);
}
