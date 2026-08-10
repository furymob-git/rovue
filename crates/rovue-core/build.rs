use serde::Deserialize;
use std::collections::HashMap;
use std::env;
use std::fs;
use std::io::Write;
use std::path::Path;

const API_DUMP_URL: &str =
    "https://raw.githubusercontent.com/MaximumADHD/Roblox-Client-Tracker/roblox/API-Dump.json";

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
