use crate::{Result, RovueError};
use serde_yaml::Value as YamlValue;

pub struct RobloxTypeParser;

impl RobloxTypeParser {
    pub fn parse_value(expected_type: &str, input: &str) -> Result<YamlValue> {
        let trimmed = input.trim();

        match expected_type {
            "boolean" | "bool" => Self::parse_boolean(trimmed),
            "number" | "float" | "double" | "int" | "int64" => Self::parse_number(trimmed),
            "Color3" | "Color3uint8" => Self::parse_color3(trimmed),
            "Content" | "ContentId" => Self::parse_content(trimmed),
            "ColorSequence" => Self::parse_color_sequence(trimmed),
            "NumberSequence" => Self::parse_number_sequence(trimmed),
            "NumberRange" => Self::parse_number_range(trimmed),
            "Vector2" | "Vector2int16" => Self::parse_vector2(trimmed),
            "Vector3" | "Vector3int16" => Self::parse_vector3(trimmed),
            "UDim" => Self::parse_udim(trimmed),
            "UDim2" => Self::parse_udim2(trimmed),
            "CFrame" => Self::parse_cframe(trimmed),
            "Rect" => Self::parse_rect(trimmed),
            "Ray" => Self::parse_ray(trimmed),
            "Faces" => Self::parse_faces(trimmed),
            "Axes" => Self::parse_axes(trimmed),
            "BrickColor" => Self::parse_brick_color(trimmed),
            "Font" => Self::parse_font(trimmed),
            "PhysicalProperties" => Self::parse_physical_properties(trimmed),
            "BinaryString" | "SharedString" | "ProtectedString" | "Instance" | "string" => {
                Ok(YamlValue::String(trimmed.to_string()))
            }
            _ => {
                if let Ok(val) = serde_yaml::from_str(trimmed) {
                    Ok(val)
                } else {
                    Ok(YamlValue::String(trimmed.to_string()))
                }
            }
        }
    }

    fn parse_content(input: &str) -> Result<YamlValue> {
        let trimmed = input.trim();
        if trimmed.is_empty()
            || trimmed.eq_ignore_ascii_case("none")
            || trimmed.eq_ignore_ascii_case("null")
            || trimmed.contains("Content(None)")
            || trimmed.contains("ContentId { url: \"\" }")
        {
            return Ok(YamlValue::String(String::new()));
        }

        let unwrapped = trimmed
            .strip_prefix("ContentId(")
            .and_then(|value| value.strip_suffix(')'))
            .or_else(|| {
                trimmed
                    .strip_prefix("Content(")
                    .and_then(|value| value.strip_suffix(')'))
            })
            .unwrap_or(trimmed)
            .trim_matches('"');

        if unwrapped.contains("url:") {
            if let Some(start) = unwrapped.find('"') {
                if let Some(end) = unwrapped[start + 1..].find('"') {
                    return Ok(YamlValue::String(
                        unwrapped[start + 1..start + 1 + end].to_string(),
                    ));
                }
            }
        }

        Ok(YamlValue::String(unwrapped.to_string()))
    }

    fn parse_boolean(input: &str) -> Result<YamlValue> {
        match input.to_lowercase().as_str() {
            "true" | "1" | "yes" | "on" => Ok(YamlValue::Bool(true)),
            "false" | "0" | "no" | "off" => Ok(YamlValue::Bool(false)),
            _ => Err(RovueError::Generic(format!(
                "Invalid boolean value '{}'. Expected true/false, 1/0, yes/no, on/off",
                input
            ))),
        }
    }

    fn parse_number(input: &str) -> Result<YamlValue> {
        if let Ok(val) = serde_yaml::from_str::<serde_yaml::Value>(input) {
            if val.is_number() {
                return Ok(val);
            }
        }
        Err(RovueError::Generic(format!(
            "Invalid number value '{}'",
            input
        )))
    }

    pub fn parse_color3(input: &str) -> Result<YamlValue> {
        let hex_str = input.trim_start_matches('#').trim();
        if (hex_str.len() == 6 || hex_str.len() == 3)
            && hex_str.chars().all(|c| c.is_ascii_hexdigit())
        {
            let full_hex = if hex_str.len() == 3 {
                let mut s = String::with_capacity(6);
                for c in hex_str.chars() {
                    s.push(c);
                    s.push(c);
                }
                s
            } else {
                hex_str.to_string()
            };
            return Ok(YamlValue::String(format!("#{}", full_hex.to_uppercase())));
        }

        match input.to_lowercase().as_str() {
            "white" => return Ok(YamlValue::String("#FFFFFF".to_string())),
            "black" => return Ok(YamlValue::String("#000000".to_string())),
            "red" => return Ok(YamlValue::String("#FF0000".to_string())),
            "green" | "lime" => return Ok(YamlValue::String("#00FF00".to_string())),
            "blue" => return Ok(YamlValue::String("#0000FF".to_string())),
            "yellow" => return Ok(YamlValue::String("#FFFF00".to_string())),
            "cyan" => return Ok(YamlValue::String("#00FFFF".to_string())),
            "magenta" => return Ok(YamlValue::String("#FF00FF".to_string())),
            "gray" | "grey" => return Ok(YamlValue::String("#808080".to_string())),
            "orange" => return Ok(YamlValue::String("#FFA500".to_string())),
            "purple" => return Ok(YamlValue::String("#800080".to_string())),
            "pink" => return Ok(YamlValue::String("#FFC0CB".to_string())),
            "brown" => return Ok(YamlValue::String("#A52A2A".to_string())),
            "silver" => return Ok(YamlValue::String("#C0C0C0".to_string())),
            "gold" => return Ok(YamlValue::String("#FFD700".to_string())),
            "teal" => return Ok(YamlValue::String("#008080".to_string())),
            "navy" => return Ok(YamlValue::String("#000080".to_string())),
            "maroon" => return Ok(YamlValue::String("#800000".to_string())),
            "olive" => return Ok(YamlValue::String("#808000".to_string())),
            _ => {}
        }

        let cleaned = input.replace(&['[', ']', '(', ')', '{', '}'][..], "");
        let parts: Vec<&str> = cleaned
            .split(&[',', ' '][..])
            .filter(|s| !s.is_empty())
            .collect();

        if parts.len() == 3 {
            let parsed_floats: std::result::Result<Vec<f64>, _> =
                parts.iter().map(|s| s.parse::<f64>()).collect();
            if let Ok(nums) = parsed_floats {
                let r = nums[0];
                let g = nums[1];
                let b = nums[2];

                let is_float_mode = parts.iter().any(|p| p.contains('.'))
                    || (r <= 1.0 && g <= 1.0 && b <= 1.0 && (r > 0.0 || g > 0.0 || b > 0.0));

                let (r_byte, g_byte, b_byte) = if is_float_mode {
                    (
                        (r * 255.0).round() as u8,
                        (g * 255.0).round() as u8,
                        (b * 255.0).round() as u8,
                    )
                } else {
                    (
                        r.clamp(0.0, 255.0) as u8,
                        g.clamp(0.0, 255.0) as u8,
                        b.clamp(0.0, 255.0) as u8,
                    )
                };

                return Ok(YamlValue::String(format!(
                    "#{:02X}{:02X}{:02X}",
                    r_byte, g_byte, b_byte
                )));
            }
        }

        Err(RovueError::Generic(format!(
            "Invalid Color3 value '{}'. Expected hex format (#FFFFFF), RGB (255,255,255), float RGB (1.0,1.0,1.0), or color name",
            input
        )))
    }

    fn parse_color_sequence(input: &str) -> Result<YamlValue> {
        let parts: Vec<&str> = if input.contains(';') {
            input
                .split(';')
                .map(|s| s.trim())
                .filter(|s| !s.is_empty())
                .collect()
        } else {
            input
                .split(',')
                .map(|s| s.trim())
                .filter(|s| !s.is_empty())
                .collect()
        };
        let mut keypoints = Vec::new();

        if parts.len() == 1 {
            let col = Self::parse_color3(parts[0])?;
            keypoints.push(YamlValue::Sequence(vec![
                YamlValue::Number(0.into()),
                col.clone(),
            ]));
            keypoints.push(YamlValue::Sequence(vec![YamlValue::Number(1.into()), col]));
        } else {
            let total = parts.len();
            for (idx, part) in parts.iter().enumerate() {
                let tokens: Vec<&str> = part.split_whitespace().collect();
                if tokens.len() == 2 {
                    if let Ok(time) = tokens[0].parse::<f64>() {
                        let col = Self::parse_color3(tokens[1])?;
                        keypoints.push(YamlValue::Sequence(vec![
                            serde_yaml::from_str(tokens[0])
                                .unwrap_or_else(|_| YamlValue::Number(time.into())),
                            col,
                        ]));
                        continue;
                    }
                }
                let time = idx as f64 / (total - 1) as f64;
                let col = Self::parse_color3(part)?;
                keypoints.push(YamlValue::Sequence(vec![
                    serde_yaml::from_str(&time.to_string())
                        .unwrap_or_else(|_| YamlValue::Number(time.into())),
                    col,
                ]));
            }
        }

        Ok(YamlValue::Sequence(keypoints))
    }

    fn parse_number_sequence(input: &str) -> Result<YamlValue> {
        let parts: Vec<&str> = if input.contains(';') {
            input
                .split(';')
                .map(|s| s.trim())
                .filter(|s| !s.is_empty())
                .collect()
        } else {
            input
                .split(',')
                .map(|s| s.trim())
                .filter(|s| !s.is_empty())
                .collect()
        };
        let mut keypoints = Vec::new();

        if parts.len() == 1 {
            if let Ok(val) = parts[0].parse::<f64>() {
                let num_val = serde_yaml::from_str(parts[0])
                    .unwrap_or_else(|_| YamlValue::Number(val.into()));
                keypoints.push(YamlValue::Sequence(vec![
                    YamlValue::Number(0.into()),
                    num_val.clone(),
                ]));
                keypoints.push(YamlValue::Sequence(vec![
                    YamlValue::Number(1.into()),
                    num_val,
                ]));
                return Ok(YamlValue::Sequence(keypoints));
            }
        }

        for (idx, part) in parts.iter().enumerate() {
            let tokens: Vec<&str> = part.split_whitespace().collect();
            if tokens.len() >= 2 {
                if let (Ok(time), Ok(val)) = (tokens[0].parse::<f64>(), tokens[1].parse::<f64>()) {
                    let time_val = serde_yaml::from_str(tokens[0])
                        .unwrap_or_else(|_| YamlValue::Number(time.into()));
                    let num_val = serde_yaml::from_str(tokens[1])
                        .unwrap_or_else(|_| YamlValue::Number(val.into()));
                    let mut kp = vec![time_val, num_val];
                    if tokens.len() >= 3 {
                        if let Ok(env) = tokens[2].parse::<f64>() {
                            kp.push(
                                serde_yaml::from_str(tokens[2])
                                    .unwrap_or_else(|_| YamlValue::Number(env.into())),
                            );
                        }
                    }
                    keypoints.push(YamlValue::Sequence(kp));
                    continue;
                }
            }
            if let Ok(val) = part.parse::<f64>() {
                let time = idx as f64 / (parts.len() - 1).max(1) as f64;
                keypoints.push(YamlValue::Sequence(vec![
                    serde_yaml::from_str(&time.to_string())
                        .unwrap_or_else(|_| YamlValue::Number(time.into())),
                    serde_yaml::from_str(part).unwrap_or_else(|_| YamlValue::Number(val.into())),
                ]));
            }
        }

        if !keypoints.is_empty() {
            Ok(YamlValue::Sequence(keypoints))
        } else {
            Err(RovueError::Generic(format!(
                "Invalid NumberSequence value '{}'",
                input
            )))
        }
    }

    fn parse_number_range(input: &str) -> Result<YamlValue> {
        let cleaned = input.replace(&['[', ']', '(', ')', '{', '}'][..], "");
        let parts: Vec<&str> = cleaned
            .split(&[',', ' '][..])
            .filter(|s| !s.is_empty())
            .collect();
        if parts.len() == 1 {
            if let Ok(n) = parts[0].parse::<f64>() {
                let val =
                    serde_yaml::from_str(parts[0]).unwrap_or_else(|_| YamlValue::Number(n.into()));
                return Ok(YamlValue::Sequence(vec![val.clone(), val]));
            }
        } else if parts.len() == 2 {
            if let (Ok(min), Ok(max)) = (parts[0].parse::<f64>(), parts[1].parse::<f64>()) {
                let val_min = serde_yaml::from_str(parts[0])
                    .unwrap_or_else(|_| YamlValue::Number(min.into()));
                let val_max = serde_yaml::from_str(parts[1])
                    .unwrap_or_else(|_| YamlValue::Number(max.into()));
                return Ok(YamlValue::Sequence(vec![val_min, val_max]));
            }
        }
        Err(RovueError::Generic(format!(
            "Invalid NumberRange value '{}'. Expected min, max (e.g. 0, 10)",
            input
        )))
    }

    fn parse_vector2(input: &str) -> Result<YamlValue> {
        let cleaned = input.replace(&['[', ']', '(', ')', '{', '}'][..], "");
        let parts: Vec<&str> = cleaned
            .split(&[',', ' '][..])
            .filter(|s| !s.is_empty())
            .collect();
        if parts.len() == 2 {
            if let (Ok(x), Ok(y)) = (parts[0].parse::<f64>(), parts[1].parse::<f64>()) {
                let seq = vec![
                    serde_yaml::from_str(parts[0]).unwrap_or_else(|_| YamlValue::Number(x.into())),
                    serde_yaml::from_str(parts[1]).unwrap_or_else(|_| YamlValue::Number(y.into())),
                ];
                return Ok(YamlValue::Sequence(seq));
            }
        }
        Err(RovueError::Generic(format!(
            "Invalid Vector2 value '{}'. Expected format: X, Y (e.g. 10, 20)",
            input
        )))
    }

    fn parse_vector3(input: &str) -> Result<YamlValue> {
        let cleaned = input.replace(&['[', ']', '(', ')', '{', '}'][..], "");
        let parts: Vec<&str> = cleaned
            .split(&[',', ' '][..])
            .filter(|s| !s.is_empty())
            .collect();
        if parts.len() == 3 {
            if let (Ok(x), Ok(y), Ok(z)) = (
                parts[0].parse::<f64>(),
                parts[1].parse::<f64>(),
                parts[2].parse::<f64>(),
            ) {
                let seq = vec![
                    serde_yaml::from_str(parts[0]).unwrap_or_else(|_| YamlValue::Number(x.into())),
                    serde_yaml::from_str(parts[1]).unwrap_or_else(|_| YamlValue::Number(y.into())),
                    serde_yaml::from_str(parts[2]).unwrap_or_else(|_| YamlValue::Number(z.into())),
                ];
                return Ok(YamlValue::Sequence(seq));
            }
        }
        Err(RovueError::Generic(format!(
            "Invalid Vector3 value '{}'. Expected format: X, Y, Z (e.g. 10, 20, 30)",
            input
        )))
    }

    fn parse_udim(input: &str) -> Result<YamlValue> {
        let cleaned = input.replace(&['[', ']', '(', ')', '{', '}'][..], "");
        let parts: Vec<&str> = cleaned
            .split(&[',', ' '][..])
            .filter(|s| !s.is_empty())
            .collect();
        if parts.len() == 2 {
            if let (Ok(s), Ok(o)) = (parts[0].parse::<f64>(), parts[1].parse::<i64>()) {
                let seq = vec![
                    serde_yaml::from_str(parts[0]).unwrap_or_else(|_| YamlValue::Number(s.into())),
                    YamlValue::Number(o.into()),
                ];
                return Ok(YamlValue::Sequence(seq));
            }
        }
        Err(RovueError::Generic(format!(
            "Invalid UDim value '{}'. Expected format: Scale, Offset (e.g. 1, 10)",
            input
        )))
    }

    fn parse_udim2(input: &str) -> Result<YamlValue> {
        let cleaned = input.replace(&['[', ']', '(', ')', '{', '}'][..], "");
        let parts: Vec<&str> = cleaned
            .split(&[',', ' '][..])
            .filter(|s| !s.is_empty())
            .collect();
        if parts.len() == 4 {
            let parsed_nums: std::result::Result<Vec<f64>, _> =
                parts.iter().map(|s| s.parse::<f64>()).collect();
            if let Ok(nums) = parsed_nums {
                let seq = nums
                    .into_iter()
                    .map(|n| {
                        if n.fract() == 0.0 {
                            YamlValue::Number((n as i64).into())
                        } else {
                            serde_yaml::from_str(&n.to_string())
                                .unwrap_or_else(|_| YamlValue::Number(n.into()))
                        }
                    })
                    .collect();
                return Ok(YamlValue::Sequence(seq));
            }
        }
        Err(RovueError::Generic(format!(
            "Invalid UDim2 value '{}'. Expected format: XScale, XOffset, YScale, YOffset (e.g. 1, 0, 1, 0)",
            input
        )))
    }

    fn parse_cframe(input: &str) -> Result<YamlValue> {
        let cleaned = input.replace(&['[', ']', '(', ')', '{', '}'][..], "");
        let parts: Vec<&str> = cleaned
            .split(&[',', ' '][..])
            .filter(|s| !s.is_empty())
            .collect();
        if parts.len() == 3 || parts.len() == 6 || parts.len() == 12 {
            let parsed_nums: std::result::Result<Vec<f64>, _> =
                parts.iter().map(|s| s.parse::<f64>()).collect();
            if let Ok(nums) = parsed_nums {
                let cframe_12 = if nums.len() == 3 {
                    vec![
                        nums[0], nums[1], nums[2], 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0,
                    ]
                } else if nums.len() == 6 {
                    let rad_pitch = nums[3] * std::f64::consts::PI / 180.0;
                    let rad_yaw = nums[4] * std::f64::consts::PI / 180.0;
                    let rad_roll = nums[5] * std::f64::consts::PI / 180.0;

                    let (sp, cp) = rad_pitch.sin_cos();
                    let (sy, cy) = rad_yaw.sin_cos();
                    let (sr, cr) = rad_roll.sin_cos();

                    let r00 = cy * cr + sy * sp * sr;
                    let r01 = -cy * sr + sy * sp * cr;
                    let r02 = sy * cp;
                    let r10 = cp * sr;
                    let r11 = cp * cr;
                    let r12 = -sp;
                    let r20 = -sy * cr + cy * sp * sr;
                    let r21 = sy * sr + cy * sp * cr;
                    let r22 = cy * cp;

                    vec![
                        nums[0], nums[1], nums[2], r00, r01, r02, r10, r11, r12, r20, r21, r22,
                    ]
                } else {
                    nums
                };

                let seq = cframe_12
                    .into_iter()
                    .map(|n| {
                        let rounded = (n * 1000000.0).round() / 1000000.0;
                        if rounded.fract() == 0.0 {
                            YamlValue::Number((rounded as i64).into())
                        } else {
                            serde_yaml::from_str(&rounded.to_string())
                                .unwrap_or_else(|_| YamlValue::Number(rounded.into()))
                        }
                    })
                    .collect();
                return Ok(YamlValue::Sequence(seq));
            }
        }
        Err(RovueError::Generic(format!(
            "Invalid CFrame value '{}'. Expected format: {{X, Y, Z}}, {{RX, RY, RZ}} or 12 components",
            input
        )))
    }

    fn parse_rect(input: &str) -> Result<YamlValue> {
        let cleaned = input.replace(&['[', ']', '(', ')', '{', '}'][..], "");
        let parts: Vec<&str> = cleaned
            .split(&[',', ' '][..])
            .filter(|s| !s.is_empty())
            .collect();
        if parts.len() == 4 {
            let parsed_nums: std::result::Result<Vec<f64>, _> =
                parts.iter().map(|s| s.parse::<f64>()).collect();
            if let Ok(nums) = parsed_nums {
                let seq = nums
                    .into_iter()
                    .map(|n| {
                        if n.fract() == 0.0 {
                            YamlValue::Number((n as i64).into())
                        } else {
                            serde_yaml::from_str(&n.to_string())
                                .unwrap_or_else(|_| YamlValue::Number(n.into()))
                        }
                    })
                    .collect();
                return Ok(YamlValue::Sequence(seq));
            }
        }
        Err(RovueError::Generic(format!(
            "Invalid Rect value '{}'. Expected format: MinX, MinY, MaxX, MaxY (e.g. 0, 0, 100, 100)",
            input
        )))
    }

    fn parse_ray(input: &str) -> Result<YamlValue> {
        let cleaned = input.replace(&['[', ']', '(', ')', '{', '}'][..], "");
        let parts: Vec<&str> = cleaned
            .split(&[',', ' '][..])
            .filter(|s| !s.is_empty())
            .collect();
        if parts.len() == 6 {
            let parsed_nums: std::result::Result<Vec<f64>, _> =
                parts.iter().map(|s| s.parse::<f64>()).collect();
            if let Ok(nums) = parsed_nums {
                let seq = nums
                    .into_iter()
                    .map(|n| {
                        if n.fract() == 0.0 {
                            YamlValue::Number((n as i64).into())
                        } else {
                            serde_yaml::from_str(&n.to_string())
                                .unwrap_or_else(|_| YamlValue::Number(n.into()))
                        }
                    })
                    .collect();
                return Ok(YamlValue::Sequence(seq));
            }
        }
        Err(RovueError::Generic(format!(
            "Invalid Ray value '{}'. Expected format: OrigX, OrigY, OrigZ, DirX, DirY, DirZ",
            input
        )))
    }

    fn parse_faces(input: &str) -> Result<YamlValue> {
        let parts: Vec<YamlValue> = input
            .split(&[',', ' '][..])
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .map(|s| YamlValue::String(s.to_string()))
            .collect();
        if !parts.is_empty() {
            Ok(YamlValue::Sequence(parts))
        } else {
            Err(RovueError::Generic(format!(
                "Invalid Faces value '{}'. Expected Top, Bottom, Left, Right, Front, Back",
                input
            )))
        }
    }

    fn parse_axes(input: &str) -> Result<YamlValue> {
        let parts: Vec<YamlValue> = input
            .split(&[',', ' '][..])
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .map(|s| YamlValue::String(s.to_uppercase()))
            .collect();
        if !parts.is_empty() {
            Ok(YamlValue::Sequence(parts))
        } else {
            Err(RovueError::Generic(format!(
                "Invalid Axes value '{}'. Expected X, Y, Z",
                input
            )))
        }
    }

    fn parse_brick_color(input: &str) -> Result<YamlValue> {
        if let Ok(id) = input.parse::<i64>() {
            Ok(YamlValue::Number(id.into()))
        } else {
            Ok(YamlValue::String(input.trim().to_string()))
        }
    }

    fn parse_font(input: &str) -> Result<YamlValue> {
        Ok(YamlValue::String(input.trim().to_string()))
    }

    fn parse_physical_properties(input: &str) -> Result<YamlValue> {
        if input.eq_ignore_ascii_case("default") {
            return Ok(YamlValue::String("Default".to_string()));
        }

        let cleaned = input.replace(&['[', ']', '(', ')', '{', '}'][..], "");
        let parts: Vec<&str> = cleaned
            .split(&[',', ' '][..])
            .filter(|part| !part.is_empty())
            .collect();
        if parts.len() == 5 || parts.len() == 6 {
            let values: std::result::Result<Vec<YamlValue>, _> = parts
                .iter()
                .map(|part| {
                    part.parse::<f64>().map(|number| {
                        serde_yaml::from_str(part)
                            .unwrap_or_else(|_| YamlValue::Number(number.into()))
                    })
                })
                .collect();
            return values.map(YamlValue::Sequence).map_err(|_| {
                RovueError::Generic(format!("Invalid PhysicalProperties value '{}'", input))
            });
        }

        Err(RovueError::Generic(format!(
            "Invalid PhysicalProperties value '{}'. Expected Default or 5/6 numeric components",
            input
        )))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_color3_parsing() {
        assert_eq!(
            RobloxTypeParser::parse_value("Color3", "0,0,0").unwrap(),
            YamlValue::String("#000000".to_string())
        );
        assert_eq!(
            RobloxTypeParser::parse_value("Color3", "255, 255, 255").unwrap(),
            YamlValue::String("#FFFFFF".to_string())
        );
        assert_eq!(
            RobloxTypeParser::parse_value("Color3", "red").unwrap(),
            YamlValue::String("#FF0000".to_string())
        );
        assert_eq!(
            RobloxTypeParser::parse_value("Color3", "#00FF00").unwrap(),
            YamlValue::String("#00FF00".to_string())
        );
    }

    #[test]
    fn maroon_is_not_olive_and_names_are_distinct() {
        // `maroon` used to be `#808000`, which is olive.
        assert_eq!(
            RobloxTypeParser::parse_color3("maroon").unwrap(),
            YamlValue::String("#800000".to_string())
        );
        assert_eq!(
            RobloxTypeParser::parse_color3("olive").unwrap(),
            YamlValue::String("#808000".to_string())
        );

        // Names must be distinct apart from the two documented aliases
        // (`green`/`lime` and `gray`/`grey`); a shared value is how a wrong
        // name hides.
        let aliases = [("green", "lime"), ("gray", "grey")];
        let names = [
            "white", "black", "red", "green", "lime", "blue", "yellow", "cyan", "magenta", "gray",
            "grey", "orange", "purple", "pink", "brown", "silver", "gold", "teal", "navy",
            "maroon", "olive",
        ];
        let mut by_color: std::collections::BTreeMap<String, Vec<&str>> = Default::default();
        for name in names {
            let color = RobloxTypeParser::parse_color3(name).unwrap();
            let color = color.as_str().unwrap().to_string();
            by_color.entry(color).or_default().push(name);
        }
        for (color, group) in &by_color {
            let is_alias_pair = group.len() == 2
                && aliases
                    .iter()
                    .any(|(a, b)| group.contains(a) && group.contains(b));
            assert!(
                group.len() == 1 || is_alias_pair,
                "colour {color} is shared by {group:?}"
            );
        }
    }

    #[test]
    fn test_content_defaults_are_normalized() {
        assert_eq!(
            RobloxTypeParser::parse_value("ContentId", "Content(Content(None))").unwrap(),
            YamlValue::String(String::new())
        );
        assert_eq!(
            RobloxTypeParser::parse_value(
                "ContentId",
                "ContentId(ContentId { url: \"rbxassetid://42\" })"
            )
            .unwrap(),
            YamlValue::String("rbxassetid://42".to_string())
        );
    }

    #[test]
    fn test_udim2_parsing() {
        let val = RobloxTypeParser::parse_value("UDim2", "1, 0, 1, 0").unwrap();
        assert_eq!(
            val,
            YamlValue::Sequence(vec![
                YamlValue::Number(1.into()),
                YamlValue::Number(0.into()),
                YamlValue::Number(1.into()),
                YamlValue::Number(0.into()),
            ])
        );
    }

    #[test]
    fn test_cframe_parsing() {
        let val = RobloxTypeParser::parse_value("CFrame", "0, 10, 0").unwrap();
        assert_eq!(
            val,
            YamlValue::Sequence(vec![
                YamlValue::Number(0.into()),
                YamlValue::Number(10.into()),
                YamlValue::Number(0.into()),
                YamlValue::Number(1.into()),
                YamlValue::Number(0.into()),
                YamlValue::Number(0.into()),
                YamlValue::Number(0.into()),
                YamlValue::Number(1.into()),
                YamlValue::Number(0.into()),
                YamlValue::Number(0.into()),
                YamlValue::Number(0.into()),
                YamlValue::Number(1.into()),
            ])
        );

        let val_euler = RobloxTypeParser::parse_value("CFrame", "{0, -8, 0}, {0, 0, 0}").unwrap();
        assert_eq!(
            val_euler,
            YamlValue::Sequence(vec![
                YamlValue::Number(0.into()),
                YamlValue::Number((-8).into()),
                YamlValue::Number(0.into()),
                YamlValue::Number(1.into()),
                YamlValue::Number(0.into()),
                YamlValue::Number(0.into()),
                YamlValue::Number(0.into()),
                YamlValue::Number(1.into()),
                YamlValue::Number(0.into()),
                YamlValue::Number(0.into()),
                YamlValue::Number(0.into()),
                YamlValue::Number(1.into()),
            ])
        );
    }
}
