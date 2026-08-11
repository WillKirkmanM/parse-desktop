use std::collections::{HashMap, HashSet};
use std::env;
use std::fs;
use std::process;

#[derive(Debug)]
struct Entry {
    sections: HashMap<String, HashMap<String, String>>,
}

fn valid_key(key: &str) -> bool {
    if key.is_empty() {
        return false;
    }

    let base = match key.find('[') {
        Some(pos) => {
            if !key.ends_with(']') || pos == 0 {
                return false;
            }

            let locale = &key[pos + 1..key.len() - 1];
            if locale.is_empty()
                || !locale
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '@' | '.'))
            {
                return false;
            }

            &key[..pos]
        }
        None => key,
    };

    base.chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '-')
}

fn valid_bool(value: &str) -> bool {
    matches!(value, "true" | "false")
}

fn valid_list(value: &str) -> bool {
    value.is_empty() || value.ends_with(';')
}

fn valid_exec(value: &str) -> Result<(), String> {
    if value.trim().is_empty() {
        return Err("Exec value is empty".into());
    }

    let allowed_codes = [
        'f', 'F', 'u', 'U', 'd', 'D', 'n', 'N', 'i', 'c', 'k', 'v', 'm',
    ];

    let chars: Vec<char> = value.chars().collect();
    let mut i = 0;

    while i < chars.len() {
        if chars[i] == '%' {
            if i + 1 >= chars.len() {
                return Err("Exec ends with an incomplete field code".into());
            }

            let code = chars[i + 1];

            if code != '%' && !allowed_codes.contains(&code) {
                return Err(format!("unsupported Exec field code %{code}"));
            }

            i += 2;
        } else {
            i += 1;
        }
    }

    Ok(())
}

fn parse(input: &str) -> Result<Entry, Vec<String>> {
    let mut errors = Vec::new();
    let mut sections: HashMap<String, HashMap<String, String>> = HashMap::new();
    let mut seen_sections = HashSet::new();
    let mut current_section: Option<String> = None;

    if input.contains('\0') {
        errors.push("input contains NUL bytes".into());
    }

    for (index, raw_line) in input.lines().enumerate() {
        let line_no = index + 1;
        let line = raw_line.trim();

        if line.is_empty() || line.starts_with('#') {
            continue;
        }

        if line.starts_with('[') {
            if !line.ends_with(']') {
                errors.push(format!("line {line_no}: malformed section header"));
                continue;
            }

            let name = &line[1..line.len() - 1];

            if name.is_empty() {
                errors.push(format!("line {line_no}: empty section name"));
                continue;
            }

            if !seen_sections.insert(name.to_string()) {
                errors.push(format!("line {line_no}: duplicate section [{name}]"));
            }

            sections.entry(name.to_string()).or_default();
            current_section = Some(name.to_string());
            continue;
        }

        let Some(section) = current_section.as_ref() else {
            errors.push(format!(
                "line {line_no}: key-value pair appears before a section"
            ));
            continue;
        };

        let Some((key, value)) = raw_line.split_once('=') else {
            errors.push(format!("line {line_no}: expected Key=Value"));
            continue;
        };

        let key = key.trim();

        if !valid_key(key) {
            errors.push(format!("line {line_no}: invalid key '{key}'"));
            continue;
        }

        let map = sections.get_mut(section).unwrap();

        if map.contains_key(key) {
            errors.push(format!(
                "line {line_no}: duplicate key '{key}' in [{section}]"
            ));
            continue;
        }

        map.insert(key.to_string(), value.to_string());
    }

    let Some(main) = sections.get("Desktop Entry") else {
        errors.push("missing required [Desktop Entry] section".into());

        return if errors.is_empty() {
            Ok(Entry { sections })
        } else {
            Err(errors)
        };
    };

    match main.get("Type").map(String::as_str) {
        None => errors.push("[Desktop Entry]: missing required Type".into()),
        Some("Application" | "Link" | "Directory") => {}
        Some(value) => errors.push(format!(
            "[Desktop Entry]: unsupported Type '{value}'"
        )),
    }

    if !main.contains_key("Name") {
        errors.push("[Desktop Entry]: missing required Name".into());
    }

    for key in [
        "Terminal",
        "NoDisplay",
        "Hidden",
        "DBusActivatable",
        "StartupNotify",
    ] {
        if let Some(value) = main.get(key)
            && !valid_bool(value) {
                errors.push(format!(
                    "[Desktop Entry]: {key} must be 'true' or 'false'"
                ));
            }
    }

    for key in ["Categories", "MimeType", "Keywords", "OnlyShowIn", "NotShowIn"] {
        if let Some(value) = main.get(key)
            && !valid_list(value) {
                errors.push(format!(
                    "[Desktop Entry]: {key} must be a semicolon-terminated list"
                ));
            }
    }

    if main.get("Type").map(String::as_str) == Some("Application")
        && let Some(exec) = main.get("Exec")
            && let Err(error) = valid_exec(exec) {
                errors.push(format!("[Desktop Entry]: {error}"));
            }

    if main.get("Type").map(String::as_str) == Some("Link") && !main.contains_key("URL") {
        errors.push("[Desktop Entry]: Type=Link requires URL".into());
    }

    if let Some(actions) = main.get("Actions") {
        if !valid_list(actions) {
            errors.push("[Desktop Entry]: Actions must be a semicolon-terminated list".into());
        } else {
            let names: Vec<&str> = actions
                .split(';')
                .filter(|name| !name.is_empty())
                .collect();

            let mut seen = HashSet::new();

            for name in names {
                if !seen.insert(name) {
                    errors.push(format!(
                        "[Desktop Entry]: duplicate action '{name}'"
                    ));
                }

                let section_name = format!("Desktop Action {name}");

                match sections.get(&section_name) {
                    None => errors.push(format!(
                        "[Desktop Entry]: action '{name}' has no [{section_name}] section"
                    )),
                    Some(action) => {
                        if !action.contains_key("Name") {
                            errors.push(format!(
                                "[{section_name}]: missing required Name"
                            ));
                        }

                        if !action.contains_key("Exec") {
                            errors.push(format!(
                                "[{section_name}]: missing required Exec"
                            ));
                        } else if let Some(exec) = action.get("Exec")
                            && let Err(error) = valid_exec(exec) {
                                errors.push(format!("[{section_name}]: {error}"));
                            }
                    }
                }
            }
        }
    }

    for section in sections.keys() {
        if section != "Desktop Entry" && !section.starts_with("Desktop Action ") {
            errors.push(format!("unknown section [{section}]"));
        }
    }

    if errors.is_empty() {
        Ok(Entry { sections })
    } else {
        Err(errors)
    }
}

fn main() {
    let path = match env::args().nth(1) {
        Some(path) => path,
        None => {
            eprintln!("Usage: parse-desktop <file.desktop>");
            process::exit(2);
        }
    };

    let input = match fs::read_to_string(&path) {
        Ok(input) => input,
        Err(error) => {
            eprintln!("{path}: {error}");
            process::exit(2);
        }
    };

    match parse(&input) {
        Ok(entry) => {
            let key_count: usize = entry.sections.values().map(HashMap::len).sum();

            println!("Valid desktop entry");
            println!("Sections: {}", entry.sections.len());
            println!("Keys: {key_count}");

            if let Some(main) = entry.sections.get("Desktop Entry") {
                if let Some(name) = main.get("Name") {
                    println!("Name: {name}");
                }

                if let Some(kind) = main.get("Type") {
                    println!("Type: {kind}");
                }
            }
        }
        Err(errors) => {
            eprintln!("Invalid desktop entry:");

            for error in errors {
                eprintln!("  - {error}");
            }

            process::exit(1);
        }
    }
}