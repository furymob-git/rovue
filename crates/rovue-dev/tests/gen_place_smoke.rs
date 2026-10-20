//! `gen-place` must emit a place rbx_xml can read back, covering more than a
//! hundred classes.

use rovue_dev::gen_place;
use std::collections::BTreeSet;

#[test]
fn generated_place_round_trips_and_covers_many_classes() {
    let work = std::env::temp_dir().join(format!("rovue-dev-gen-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&work);
    let out = work.join("defaults-place.rbxlx");

    let report = gen_place::generate(&out).expect("generate place");
    assert!(out.is_file(), "place file should exist");
    assert!(
        report.class_count > 100,
        "only {} creatable classes",
        report.class_count
    );
    let size = std::fs::metadata(&out).expect("metadata").len();
    assert!(size > 0, "place should not be empty");

    let dom = rbx_xml::from_reader(
        std::fs::File::open(&out).expect("open"),
        rbx_xml::DecodeOptions::new(),
    )
    .expect("generated place should decode");

    let mut classes = BTreeSet::new();
    let mut queue: Vec<_> = dom.root().children().to_vec();
    while let Some(referent) = queue.pop() {
        if let Some(instance) = dom.get_by_ref(referent) {
            classes.insert(instance.class.clone());
            queue.extend(instance.children().iter().copied());
        }
    }

    assert!(
        classes.len() > 100,
        "decoded only {} classes",
        classes.len()
    );
    assert_eq!(
        classes.len(),
        report.item_count,
        "every item is a distinct class"
    );

    let _ = std::fs::remove_dir_all(&work);
}
