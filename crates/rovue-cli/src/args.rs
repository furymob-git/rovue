#[derive(Debug, Default)]
pub struct ParsedSetArgs {
    pub properties: Vec<(String, String)>,
    pub attributes: Vec<(String, String)>,
    pub tags: Vec<String>,
    pub force: bool,
}

impl ParsedSetArgs {
    pub fn parse(args: Vec<String>, initial_force: bool) -> Self {
        let mut parsed = Self {
            force: initial_force,
            ..Default::default()
        };

        let mut iter = args.into_iter().peekable();
        while let Some(arg) = iter.next() {
            if arg.eq_ignore_ascii_case("-f") || arg.eq_ignore_ascii_case("--force") {
                parsed.force = true;
                continue;
            }

            if arg.eq_ignore_ascii_case("-p") || arg.eq_ignore_ascii_case("--property") {
                if let Some(prop_name) = iter.next() {
                    if prop_name.contains('=') {
                        let mut parts = prop_name.splitn(2, '=');
                        let k = parts.next().unwrap_or("").to_string();
                        let v = parts.next().unwrap_or("").to_string();
                        parsed
                            .properties
                            .push((k.trim_start_matches('-').to_string(), v));
                    } else {
                        let val = if iter.peek().is_some_and(|next| {
                            !next.starts_with('-') || next.parse::<f64>().is_ok()
                        }) {
                            iter.next().unwrap()
                        } else {
                            "true".to_string()
                        };
                        parsed
                            .properties
                            .push((prop_name.trim_start_matches('-').to_string(), val));
                    }
                }
                continue;
            }

            if arg.eq_ignore_ascii_case("-a") || arg.eq_ignore_ascii_case("--attribute") {
                if let Some(attr_name) = iter.next() {
                    if attr_name.contains('=') {
                        let mut parts = attr_name.splitn(2, '=');
                        let k = parts.next().unwrap_or("").to_string();
                        let v = parts.next().unwrap_or("").to_string();
                        parsed.attributes.push((k, v));
                    } else {
                        let val = if iter.peek().is_some_and(|next| {
                            !next.starts_with('-') || next.parse::<f64>().is_ok()
                        }) {
                            iter.next().unwrap()
                        } else {
                            "true".to_string()
                        };
                        parsed.attributes.push((attr_name, val));
                    }
                }
                continue;
            }

            if arg.eq_ignore_ascii_case("-t") || arg.eq_ignore_ascii_case("--tag") {
                if let Some(tag_val) = iter.next() {
                    for t in tag_val.split(',') {
                        let t = t.trim();
                        if !t.is_empty() {
                            parsed.tags.push(t.to_string());
                        }
                    }
                }
                continue;
            }

            if arg.contains('=') {
                let mut parts = arg.splitn(2, '=');
                let k = parts
                    .next()
                    .unwrap_or("")
                    .trim_start_matches('-')
                    .to_string();
                let v = parts.next().unwrap_or("").to_string();
                if !k.is_empty() {
                    if k.eq_ignore_ascii_case("force") || k.eq_ignore_ascii_case("f") {
                        parsed.force = v.parse().unwrap_or(true);
                    } else {
                        parsed.properties.push((k, v));
                    }
                }
            } else if arg.starts_with('-') {
                let k = arg.trim_start_matches('-').to_string();
                let v = if iter
                    .peek()
                    .is_some_and(|next| !next.starts_with('-') || next.parse::<f64>().is_ok())
                {
                    iter.next().unwrap()
                } else {
                    "true".to_string()
                };
                if !k.is_empty() {
                    if k.eq_ignore_ascii_case("force") || k.eq_ignore_ascii_case("f") {
                        parsed.force = v.parse().unwrap_or(true);
                    } else {
                        parsed.properties.push((k, v));
                    }
                }
            }
        }

        parsed
    }
}

#[derive(Debug, Default)]
pub struct ParsedTargetArgs {
    pub properties: Vec<String>,
    pub all_properties: bool,
    pub attributes: Vec<String>,
    pub all_attributes: bool,
    pub tags: Vec<String>,
    pub all_tags: bool,
}

impl ParsedTargetArgs {
    pub fn parse(args: Vec<String>) -> Self {
        let mut parsed = Self::default();
        let mut iter = args.into_iter().peekable();

        while let Some(arg) = iter.next() {
            if arg.eq_ignore_ascii_case("-p") || arg.eq_ignore_ascii_case("--property") {
                if iter.peek().is_some_and(|next| !next.starts_with('-')) {
                    parsed
                        .properties
                        .push(iter.next().unwrap().trim_start_matches('-').to_string());
                } else {
                    parsed.all_properties = true;
                }
                continue;
            }

            if arg.eq_ignore_ascii_case("-a") || arg.eq_ignore_ascii_case("--attribute") {
                if iter.peek().is_some_and(|next| !next.starts_with('-')) {
                    parsed.attributes.push(iter.next().unwrap());
                } else {
                    parsed.all_attributes = true;
                }
                continue;
            }

            if arg.eq_ignore_ascii_case("-t") || arg.eq_ignore_ascii_case("--tag") {
                if iter.peek().is_some_and(|next| !next.starts_with('-')) {
                    let tag_val = iter.next().unwrap();
                    for t in tag_val.split(',') {
                        let t = t.trim();
                        if !t.is_empty() {
                            parsed.tags.push(t.to_string());
                        }
                    }
                } else {
                    parsed.all_tags = true;
                }
                continue;
            }

            let clean = arg.trim_start_matches('-').to_string();
            if !clean.is_empty() {
                parsed.properties.push(clean);
            }
        }

        parsed
    }

    pub fn has_any_query(&self) -> bool {
        !self.properties.is_empty()
            || self.all_properties
            || !self.attributes.is_empty()
            || self.all_attributes
            || !self.tags.is_empty()
            || self.all_tags
    }

    pub fn total_targets_count(&self) -> usize {
        self.properties.len()
            + if self.all_properties { 1 } else { 0 }
            + self.attributes.len()
            + if self.all_attributes { 1 } else { 0 }
            + self.tags.len()
            + if self.all_tags { 1 } else { 0 }
    }
}
