use std::collections::{BTreeMap, BTreeSet};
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
    activated: BTreeSet<String>,
}

impl SkillRegistry {
    pub fn discover() -> Self {
        let mut skills = BTreeMap::new();
        let mut diagnostics = Vec::new();
        for (group, root) in skills_roots() {
            for skill_dir in skill_dirs(&root) {
                if let Some(skill) = load_skill(&skill_dir, &group, &mut diagnostics) {
                    skills.entry(skill.name.clone()).or_insert(skill);
                }
            }
        }
        Self {
            skills,
            diagnostics,
            activated: BTreeSet::new(),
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

    pub fn listing(&self, emphasize: impl Fn(&str) -> String) -> String {
        let mut skills: Vec<&Skill> = self.skills.values().collect();
        skills.sort_by_key(|skill| skill.group.as_str());
        let mut out = String::from("# skills\n");
        let mut group = "";
        for skill in skills {
            if skill.group != group {
                group = &skill.group;
                let _ = writeln!(out, "  {group}");
            }
            let _ = writeln!(
                out,
                "    {} — {}",
                emphasize(&skill.name),
                skill.description
            );
        }
        if !self.activated.is_empty() {
            let active: Vec<String> = self.activated.iter().map(|name| emphasize(name)).collect();
            let _ = writeln!(out, "active: {}", active.join(", "));
        }
        out.trim_end().to_string()
    }

    pub fn empty_listing(&self) -> String {
        let mut out = String::from("no skills discovered; scanned:");
        for (dir, _) in skills_roots() {
            let _ = write!(out, "\n  {dir}");
        }
        out
    }

    pub fn diagnostics(&self) -> &[String] {
        &self.diagnostics
    }

    pub fn activate(&mut self, name: &str) -> Result<String, String> {
        let Some(skill) = self.skills.get(name) else {
            return Err(if self.skills.is_empty() {
                "no skills available".to_string()
            } else {
                let available = self.names().join(", ");
                format!("no skill named '{name}'; available: {available}")
            });
        };
        if !self.activated.insert(name.to_string()) {
            return Err(format!(
                "skill '{name}' is already active in this conversation"
            ));
        }
        Ok(activation_content(skill))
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

fn sorted_entries(dir: &Path) -> Vec<PathBuf> {
    let mut paths: Vec<PathBuf> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .filter_map(|entry| Some(entry.ok()?.path()))
        .collect();
    paths.sort();
    paths
}

fn skill_dirs(root: &Path) -> Vec<PathBuf> {
    let mut dirs = sorted_entries(root);
    dirs.retain(|path| {
        path.is_dir()
            && path
                .file_name()
                .is_none_or(|name| !name.to_string_lossy().starts_with('.'))
    });
    dirs
}

fn load_skill(dir: &Path, group: &str, diagnostics: &mut Vec<String>) -> Option<Skill> {
    let text = fs::read_to_string(dir.join("SKILL.md")).ok()?;
    let dir_name = dir
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mut fail = |reason: String| {
        diagnostics.push(format!("error: {group}/{dir_name}/SKILL.md — {reason}"));
        None
    };
    let Some((frontmatter, body)) = split_frontmatter(&text) else {
        return fail("missing YAML frontmatter".to_string());
    };
    let frontmatter: Frontmatter = match noyalib::from_str(frontmatter) {
        Ok(frontmatter) => frontmatter,
        Err(e) => return fail(format!("invalid frontmatter: {e}")),
    };
    let description = frontmatter.description.unwrap_or_default();
    if description.trim().is_empty() {
        return fail("missing description; skipped".to_string());
    }
    Some(Skill {
        name: frontmatter.name.unwrap_or(dir_name),
        description: description.trim().to_string(),
        dir: dir.to_path_buf(),
        body: body.to_string(),
        group: group.to_string(),
    })
}

fn split_frontmatter(text: &str) -> Option<(&str, &str)> {
    let mut lines = text.split_inclusive('\n');
    let start = lines.next().filter(|line| line.trim_end() == "---")?.len();
    let mut end = start;
    for line in lines {
        if line.trim_end() == "---" {
            return Some((&text[start..end], text[end + line.len()..].trim()));
        }
        end += line.len();
    }
    None
}

fn activation_content(skill: &Skill) -> String {
    let mut out = format!("Skill: {}\n\n{}", skill.name, skill.body);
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

fn collect_files(base: &Path, dir: &Path, out: &mut Vec<String>) {
    for path in sorted_entries(dir) {
        if dir == base && path.file_name().is_some_and(|name| name == "SKILL.md") {
            continue;
        }
        if path.is_dir() {
            collect_files(base, &path, out);
        } else if path.is_file()
            && let Ok(rel) = path.strip_prefix(base)
        {
            out.push(rel.display().to_string());
        }
    }
}
