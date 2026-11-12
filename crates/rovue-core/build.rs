//! Build-time data for the explorer.
//!
//! This used to download the mutable Roblox-Client-Tracker API dump to bake a
//! property-category table into the binary. That table was a third, independent
//! answer to "what does Studio show?" — and a stale one, because the tracker
//! moves under the build. Categories now come from the live-Studio catalogue in
//! `assets/studio-api.json`, so only the explorer order is generated here.

use std::collections::HashMap;
use std::env;
use std::fs;
use std::io::Write;
use std::path::Path;

const REFLECTION_METADATA_URL: &str =
    "https://raw.githubusercontent.com/MaximumADHD/Roblox-Client-Tracker/roblox/ReflectionMetadata.xml";

fn main() {
    println!("cargo:rerun-if-changed=build.rs");

    let out_dir = env::var("OUT_DIR").unwrap();
    let explorer_orders_path = Path::new(&out_dir).join("explorer_orders.rs");

    let explorer_orders = match download_explorer_orders() {
        Ok(orders) => orders,
        Err(error) => {
            eprintln!("cargo:warning=Failed to download Roblox Explorer metadata: {error}. Explorer order will fallback to name.");
            HashMap::new()
        }
    };
    write_explorer_orders(&explorer_orders_path, &explorer_orders).unwrap();
}

fn download_explorer_orders() -> Result<HashMap<String, i32>, Box<dyn std::error::Error>> {
    let xml = ureq::get(REFLECTION_METADATA_URL).call()?.into_string()?;
    let mut orders = HashMap::new();

    // ReflectionMetadataClass entries are serialized one after another. The
    // first Name/ExplorerOrder values in each segment belong to that class;
    // nested metadata entries appear after the class properties.
    for segment in xml
        .split("<Item class=\"ReflectionMetadataClass\">")
        .skip(1)
    {
        let Some(class_name) = extract_xml_string(segment, "Name") else {
            continue;
        };
        let Some(order) = extract_xml_string(segment, "ExplorerOrder") else {
            continue;
        };
        if let Ok(order) = order.parse::<i32>() {
            orders.insert(class_name, order);
        }
    }

    Ok(orders)
}

fn extract_xml_string(segment: &str, property: &str) -> Option<String> {
    let prefix = format!("<string name=\"{property}\">");
    let start = segment.find(&prefix)? + prefix.len();
    let end = segment[start..].find("</string>")? + start;
    Some(segment[start..end].trim().to_string())
}

fn write_explorer_orders(path: &Path, orders: &HashMap<String, i32>) -> std::io::Result<()> {
    let mut file = fs::File::create(path)?;
    writeln!(file, "use std::collections::BTreeMap;")?;
    writeln!(file, "pub fn all() -> BTreeMap<&'static str, i32> {{")?;
    writeln!(file, "    let mut orders = BTreeMap::new();")?;

    let mut sorted: Vec<_> = orders.iter().collect();
    sorted.sort_by_key(|(left, _)| *left);
    for (class_name, order) in sorted {
        let escaped = class_name.replace('\\', "\\\\").replace('"', "\\\"");
        writeln!(file, "    orders.insert(\"{escaped}\", {order});")?;
    }

    writeln!(file, "    orders")?;
    writeln!(file, "}}")?;
    Ok(())
}
