use std::collections::{BTreeMap, HashSet};
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};

use serde::Deserialize;

const CLIENT_DIRS: [&str; 3] = [".agents", ".umbra", ".claude"];

#[derive(Deserialize)]
struct Frontmatter {
    name: Option<String>,
    description: Option<String>,
}

pub struct Skill {
    name: String,
    description: String,
    dir: PathBuf,
    body: String,
    group: String,
}

pub struct SkillRegistry {
    skills: BTreeMap<String, Skill>,
    diagnostics: Vec<String>,
    activated: HashSet<String>,
    scanned_dirs: Vec<String>,
}

impl SkillRegistry {
    pub fn discover() -> Self {
        let scanned = skills_roots();
        let mut skills = BTreeMap::new();
        let mut diagnostics = Vec::new();
        for (dir, root) in &scanned {
            for skill_dir in skill_dirs(root) {
                if let Some(skill) = load_skill(&skill_dir, dir, &mut diagnostics) {
                    skills.entry(skill.name.clone()).or_insert(skill);
                }
            }
        }
        Self {
            skills,
            diagnostics,
            activated: HashSet::new(),
            scanned_dirs: scanned.into_iter().map(|(dir, _)| dir).collect(),
        }
    }

    pub fn reset_activations(&mut self) {
        self.activated.clear();
    }

    pub fn names(&self) -> Vec<&str> {
        self.skills.keys().map(String::as_str).collect()
    }

    pub fn has_skills(&self) -> bool {
        !self.skills.is_empty()
    }

    pub fn listing(&self) -> String {
        let mut out = String::new();
        out.push_str("# skills\n");
        let mut rows: Vec<(&str, &str, &str)> = self
            .skills
            .values()
            .map(|skill| {
                (
                    skill.group.as_str(),
                    skill.name.as_str(),
                    skill.description.as_str(),
                )
            })
            .collect();
        rows.sort();
        let mut current_group = "";
        for (row_group, name, description) in rows {
            if row_group != current_group {
                let _ = writeln!(out, "  {row_group}");
                current_group = row_group;
            }
            let _ = writeln!(out, "    *{name}* — {description}");
        }
        if !self.activated.is_empty() {
            let mut active: Vec<String> = self.activated.iter().map(|k| format!("*{k}*")).collect();
            active.sort();
            let _ = writeln!(out, "active: {}", active.join(", "));
        }
        out.trim_end().to_string()
    }

    pub fn empty_listing(&self) -> String {
        let mut out = String::new();
        out.push_str("no skills discovered; scanned:\n");
        for dir in &self.scanned_dirs {
            let _ = writeln!(out, "  {dir}");
        }
        out.trim_end().to_string()
    }

    pub fn diagnostics(&self) -> &[String] {
        &self.diagnostics
    }

    pub fn activate(&mut self, name: &str) -> String {
        if let Some(skill) = self.skills.get(name) {
            if !self.activated.insert(name.to_string()) {
                return format!("skill '{name}' is already active in this conversation");
            }
            return activation_content(name, skill);
        }
        if self.skills.is_empty() {
            "no skills available".to_string()
        } else {
            let available: Vec<String> = self.skills.keys().map(|k| format!("*{k}*")).collect();
            format!(
                "no skill named '{name}'; available: {}",
                available.join(", ")
            )
        }
    }
}

fn skills_roots() -> Vec<(String, PathBuf)> {
    let scopes = [
        ("", std::env::current_dir().ok()),
        ("~/", std::env::var_os("HOME").map(PathBuf::from)),
    ];
    let mut roots = Vec::new();
    for (scope, base) in scopes {
        let Some(base) = base else { continue };
        for client in CLIENT_DIRS {
            roots.push((
                format!("{scope}{client}/skills"),
                base.join(client).join("skills"),
            ));
        }
    }
    roots
}

fn skill_dirs(root: &Path) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(root) else {
        return Vec::new();
    };
    let mut dirs: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.is_dir())
        .filter(|path| {
            path.file_name()
                .is_none_or(|name| !name.to_string_lossy().starts_with('.'))
        })
        .collect();
    dirs.sort();
    dirs
}

fn load_skill(dir: &Path, group: &str, diagnostics: &mut Vec<String>) -> Option<Skill> {
    let text = fs::read_to_string(dir.join("SKILL.md")).ok()?;
    let dir_name = dir
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let rel = format!("{group}/{dir_name}/SKILL.md");
    let Some((frontmatter, body)) = split_frontmatter(&text) else {
        diagnostics.push(format!("error: {rel} — missing YAML frontmatter"));
        return None;
    };
    let frontmatter: Frontmatter = match noyalib::from_str(frontmatter) {
        Ok(frontmatter) => frontmatter,
        Err(e) => {
            diagnostics.push(format!("error: {rel} — invalid frontmatter: {e}"));
            return None;
        }
    };
    let description = frontmatter
        .description
        .unwrap_or_default()
        .trim()
        .to_string();
    if description.is_empty() {
        diagnostics.push(format!("error: {rel} — missing description; skipped"));
        return None;
    }
    Some(Skill {
        name: frontmatter.name.unwrap_or(dir_name),
        description,
        dir: dir.to_path_buf(),
        body: body.to_string(),
        group: group.to_string(),
    })
}

fn split_frontmatter(text: &str) -> Option<(&str, &str)> {
    let mut lines = text.split_inclusive('\n');
    let opening = lines.next()?;
    if opening.trim_end() != "---" {
        return None;
    }
    let mut content_end = 0;
    let mut closing_offset = None;
    for line in lines {
        if line.trim_end() == "---" {
            closing_offset = Some(content_end + line.len());
            break;
        }
        content_end += line.len();
    }
    let closing = closing_offset?;
    let start = opening.len();
    Some((
        &text[start..start + content_end],
        text[start + closing..].trim(),
    ))
}

fn activation_content(name: &str, skill: &Skill) -> String {
    let mut out = format!("Skill: {name}\n\n{}", skill.body);
    let _ = writeln!(
        out,
        "\n\nSkill directory: {}\nRelative paths in this skill are relative to the skill directory.",
        skill.dir.display()
    );
    let mut files = Vec::new();
    collect_files(&skill.dir, &skill.dir, &mut files);
    if !files.is_empty() {
        let _ = writeln!(out, "\nResources:");
        for file in &files {
            let _ = writeln!(out, "  {file}");
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn listing_renders_groups_and_active_skills() {
        let registry = SkillRegistry {
            skills: BTreeMap::from([(
                "demo".to_string(),
                Skill {
                    name: "demo".to_string(),
                    description: "A demo skill".to_string(),
                    dir: PathBuf::from("/tmp/demo"),
                    body: String::new(),
                    group: ".claude/skills".to_string(),
                },
            )]),
            diagnostics: Vec::new(),
            activated: HashSet::from(["demo".to_string()]),
            scanned_dirs: Vec::new(),
        };
        let listing = registry.listing();
        assert_eq!(
            listing,
            "# skills\n  .claude/skills\n    *demo* — A demo skill\nactive: *demo*"
        );
    }
}

fn collect_files(base: &Path, dir: &Path, out: &mut Vec<String>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries.filter_map(Result::ok).map(|e| e.path()).collect();
    paths.sort();
    for path in paths {
        let is_skill_md = dir == base
            && path
                .file_name()
                .is_some_and(|name| name.to_string_lossy() == "SKILL.md");
        if is_skill_md {
            continue;
        }
        if path.is_file() {
            if let Ok(rel) = path.strip_prefix(base) {
                out.push(rel.display().to_string());
            }
        } else if path.is_dir() {
            collect_files(base, &path, out);
        }
    }
}
