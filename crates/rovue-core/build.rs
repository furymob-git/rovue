use serde::Deserialize;
use std::collections::HashMap;
use std::env;
use std::fs;
use std::io::Write;
use std::path::Path;

const API_DUMP_URL: &str =
    "https://raw.githubusercontent.com/MaximumADHD/Roblox-Client-Tracker/roblox/API-Dump.json";
const REFLECTION_METADATA_URL: &str =
    "https://raw.githubusercontent.com/MaximumADHD/Roblox-Client-Tracker/roblox/ReflectionMetadata.xml";

#[derive(Deserialize)]
struct ApiDump {
    #[serde(rename = "Classes")]
    classes: Vec<ApiClass>,
}

#[derive(Deserialize)]
struct ApiClass {
    #[serde(rename = "Name")]
    name: String,
    #[serde(rename = "Superclass", default)]
    superclass: Option<String>,
    #[serde(rename = "Members", default)]
    members: Vec<ApiMember>,
}

#[derive(Deserialize)]
struct ApiMember {
    #[serde(rename = "MemberType")]
    member_type: String,
    #[serde(rename = "Name")]
    name: String,
    #[serde(rename = "Category", default)]
    category: Option<String>,
}

fn main() {
    println!("cargo:rerun-if-changed=build.rs");

    let out_dir = env::var("OUT_DIR").unwrap();
    let dest_path = Path::new(&out_dir).join("api_categories.rs");
    let explorer_orders_path = Path::new(&out_dir).join("explorer_orders.rs");

    let categories = match download_and_parse() {
        Ok(cats) => cats,
        Err(e) => {
            eprintln!("cargo:warning=Failed to download Roblox API dump: {e}. Categories will fallback to 'Data'.");
            HashMap::new()
        }
    };

    let mut file = fs::File::create(&dest_path).unwrap();

    writeln!(file, "use std::collections::HashMap;").unwrap();
    writeln!(file, "use std::sync::LazyLock;").unwrap();
    writeln!(file).unwrap();
    writeln!(file, "/// Auto-generated from the Roblox API dump at build time with full inheritance resolution.").unwrap();
    writeln!(
        file,
        "/// Key: (ClassName, PropertyName), Value: Category string."
    )
    .unwrap();
    writeln!(
        file,
        "static API_CATEGORIES: LazyLock<HashMap<(&'static str, &'static str), &'static str>> = LazyLock::new(|| {{"
    ).unwrap();
    writeln!(
        file,
        "    let mut m = HashMap::with_capacity({});",
        categories.len()
    )
    .unwrap();

    let mut sorted: Vec<_> = categories.iter().collect();
    sorted.sort_by_key(|((c, p), _)| (c.clone(), p.clone()));

    for ((class_name, prop_name), category) in &sorted {
        let cn = class_name.replace('\\', "\\\\").replace('"', "\\\"");
        let pn = prop_name.replace('\\', "\\\\").replace('"', "\\\"");
        let cat = category.replace('\\', "\\\\").replace('"', "\\\"");
        writeln!(file, "    m.insert((\"{cn}\", \"{pn}\"), \"{cat}\");").unwrap();
    }

    writeln!(file, "    m").unwrap();
    writeln!(file, "}});").unwrap();
    writeln!(file).unwrap();

    writeln!(
        file,
        "/// Look up the category for a property from the Roblox API dump."
    )
    .unwrap();
    writeln!(file, "/// Fully resolves class inheritance at build-time.").unwrap();
    writeln!(
        file,
        "pub fn lookup_category(class_name: &str, prop_name: &str) -> &'static str {{"
    )
    .unwrap();
    writeln!(
        file,
        "    // 1. Direct lookup for exact ClassName + PropertyName"
    )
    .unwrap();
    writeln!(file, "    for ((cn, pn), cat) in API_CATEGORIES.iter() {{").unwrap();
    writeln!(file, "        if *cn == class_name && *pn == prop_name {{").unwrap();
    writeln!(file, "            return cat;").unwrap();
    writeln!(file, "        }}").unwrap();
    writeln!(file, "    }}").unwrap();
    writeln!(
        file,
        "    // 2. Case-insensitive lookup for ClassName + PropertyName"
    )
    .unwrap();
    writeln!(file, "    for ((cn, pn), cat) in API_CATEGORIES.iter() {{").unwrap();
    writeln!(
        file,
        "        if cn.eq_ignore_ascii_case(class_name) && pn.eq_ignore_ascii_case(prop_name) {{"
    )
    .unwrap();
    writeln!(file, "            return cat;").unwrap();
    writeln!(file, "        }}").unwrap();
    writeln!(file, "    }}").unwrap();
    writeln!(
        file,
        "    // 3. Fallback: Search across any class that defines this property name"
    )
    .unwrap();
    writeln!(file, "    for ((_, pn), cat) in API_CATEGORIES.iter() {{").unwrap();
    writeln!(file, "        if pn.eq_ignore_ascii_case(prop_name) {{").unwrap();
    writeln!(file, "            return cat;").unwrap();
    writeln!(file, "        }}").unwrap();
    writeln!(file, "    }}").unwrap();
    writeln!(file, "    \"Data\"").unwrap();
    writeln!(file, "}}").unwrap();

    let explorer_orders = match download_explorer_orders() {
        Ok(orders) => orders,
        Err(error) => {
            eprintln!("cargo:warning=Failed to download Roblox Explorer metadata: {error}. Explorer order will fallback to name.");
            HashMap::new()
        }
    };
    write_explorer_orders(&explorer_orders_path, &explorer_orders).unwrap();
}

fn download_and_parse() -> Result<HashMap<(String, String), String>, Box<dyn std::error::Error>> {
    let response = ureq::get(API_DUMP_URL).call()?;
    let dump: ApiDump = response.into_json()?;

    let class_map: HashMap<String, &ApiClass> =
        dump.classes.iter().map(|c| (c.name.clone(), c)).collect();

    let mut resolved_categories = HashMap::new();

    for class in &dump.classes {
        let mut curr: Option<&ApiClass> = Some(class);
        while let Some(c) = curr {
            for member in &c.members {
                if member.member_type == "Property" {
                    if let Some(ref cat) = member.category {
                        let key = (class.name.clone(), member.name.clone());
                        resolved_categories
                            .entry(key)
                            .or_insert_with(|| cat.clone());
                    }
                }
            }
            curr = c
                .superclass
                .as_ref()
                .and_then(|sc| class_map.get(sc).copied());
        }
    }

    Ok(resolved_categories)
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
