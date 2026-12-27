//! Agent Skills (`SKILL.md`) loader from `%LOCALAPPDATA%\Ultron\skills\` (F9).
//!
//! Reads user-installed skill directories containing a `SKILL.md` file with YAML frontmatter
//! (`name:` and `description:`) and produces a compact prompt index so Ultron knows what custom
//! skills are available.

use std::fs;
use std::path::{Path, PathBuf};

use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
pub struct LoadedSkill {
    pub name: String,
    pub description: String,
    pub path: PathBuf,
}

/// Scans `skills_root` for `<dir>/SKILL.md` files.
pub fn discover_skills(skills_root: &Path) -> Vec<LoadedSkill> {
    let mut out = Vec::new();
    let Ok(entries) = fs::read_dir(skills_root) else {
        return out;
    };
    for entry in entries.flatten() {
        let skill_md = entry.path().join("SKILL.md");
        if !skill_md.is_file() {
            continue;
        }
        let Ok(content) = fs::read_to_string(&skill_md) else {
            continue;
        };
        let (name, description) = parse_frontmatter(&content, &entry.file_name().to_string_lossy());
        out.push(LoadedSkill {
            name,
            description,
            path: skill_md,
        });
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

/// Formats loaded skills as a short system-prompt addendum.
pub fn format_skills_prompt(skills: &[LoadedSkill]) -> String {
    if skills.is_empty() {
        return String::new();
    }
    let mut s = String::from(
        "\n\nSkills the user has added. When one fits, read its file with read_file first and follow it:\n",
    );
    for skill in skills {
        s.push_str(&format!(
            "- {}: {} (steps in {})\n",
            skill.name,
            skill.description,
            skill.path.display()
        ));
    }
    s
}

fn parse_frontmatter(text: &str, fallback_name: &str) -> (String, String) {
    let mut name = fallback_name.to_owned();
    let mut desc = String::new();
    let trimmed = text.trim_start();
    if let Some(rest) = trimmed.strip_prefix("---")
        && let Some((fm, _)) = rest.split_once("\n---")
    {
        for line in fm.lines() {
            if let Some(val) = line.strip_prefix("name:") {
                let v = val.trim().trim_matches('"').trim_matches('\'');
                if !v.is_empty() {
                    name = v.to_owned();
                }
            } else if let Some(val) = line.strip_prefix("description:") {
                desc = val.trim().trim_matches('"').trim_matches('\'').to_owned();
            }
        }
    }
    (name, desc)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_skill_frontmatter_and_formats_prompt() {
        let md = "---\nname: daily-brief\ndescription: Summarizes morning news\n---\n# Steps\n";
        let (name, desc) = parse_frontmatter(md, "fallback");
        assert_eq!(name, "daily-brief");
        assert_eq!(desc, "Summarizes morning news");

        let prompt = format_skills_prompt(&[LoadedSkill {
            name,
            description: desc,
            path: PathBuf::from("SKILL.md"),
        }]);
        assert!(prompt.contains("daily-brief: Summarizes morning news"));
    }
}
