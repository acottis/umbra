use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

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
}

pub struct SkillRegistry {
    skills: BTreeMap<String, Skill>,
    diagnostics: Vec<String>,
}

impl SkillRegistry {
    pub fn discover() -> Self {
        let mut skills = BTreeMap::new();
        let mut diagnostics = Vec::new();
        for root in skills_roots() {
            for skill_dir in skill_dirs(&root) {
                if let Some(skill) = load_skill(&skill_dir, &mut diagnostics) {
                    skills.entry(skill.name.clone()).or_insert(skill);
                }
            }
        }
        Self {
            skills,
            diagnostics,
        }
    }

    pub fn names(&self) -> Vec<&str> {
        self.skills.keys().map(String::as_str).collect()
    }

    pub fn has_skills(&self) -> bool {
        !self.skills.is_empty()
    }

    pub fn listing(&self) -> String {
        let mut out = String::from("# Skills\n");
        for skill in self.skills.values() {
            let _ = write!(
                out,
                "## {}\n**Path:** `{}`\n{}\n",
                skill.name,
                skill.dir.display(),
                skill.description
            );
        }
        out.trim_end().to_string()
    }

    pub fn empty_listing(&self) -> String {
        let mut out = String::from("no skills discovered; scanned:");
        for dir in skills_roots() {
            let _ = writeln!(out, "\n  {}", dir.display());
        }
        out
    }

    pub fn diagnostics(&self) -> &[String] {
        &self.diagnostics
    }

    fn get(&self, name: &str) -> Result<&Skill, String> {
        let Some(skill) = self.skills.get(name) else {
            return Err(if self.skills.is_empty() {
                "no skills available".to_string()
            } else {
                let available = self.names().join(", ");
                format!("no skill named '{name}'; available: {available}")
            });
        };
        Ok(skill)
    }
}

pub struct Skills {
    registry: Arc<SkillRegistry>,
    activated: BTreeSet<String>,
}

impl Skills {
    pub fn new(registry: Arc<SkillRegistry>) -> Self {
        Self {
            registry,
            activated: BTreeSet::new(),
        }
    }

    pub fn names(&self) -> Vec<&str> {
        self.registry.names()
    }

    pub fn has_skills(&self) -> bool {
        self.registry.has_skills()
    }

    pub fn listing(&self) -> String {
        self.registry.listing()
    }

    pub fn empty_listing(&self) -> String {
        self.registry.empty_listing()
    }

    pub fn diagnostics(&self) -> &[String] {
        self.registry.diagnostics()
    }

    pub fn reset_activations(&mut self) {
        self.activated.clear();
    }

    pub fn activate(&mut self, name: &str) -> Result<String, String> {
        let skill = self.registry.get(name)?;
        if !self.activated.insert(name.to_string()) {
            return Err(format!(
                "skill '{name}' is already active in this conversation"
            ));
        }
        Ok(activation_content(skill))
    }
}

fn skills_roots() -> Vec<PathBuf> {
    let bases = [
        std::env::current_dir().ok(),
        std::env::var_os("HOME").map(PathBuf::from),
    ];
    let mut roots = Vec::new();
    for base in bases.into_iter().flatten() {
        for client in CLIENT_DIRS {
            roots.push(base.join(client).join("skills"));
        }
    }
    roots
}

/// Lists directory entries in a stable order: read_dir order is arbitrary,
/// and unsorted listings would change the prompt between runs and defeat caching.
fn sorted_entries(dir: &Path) -> Vec<PathBuf> {
    let mut paths = Vec::new();
    let Ok(entries) = fs::read_dir(dir) else {
        return paths;
    };
    for entry in entries.flatten() {
        paths.push(entry.path());
    }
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

fn load_skill(dir: &Path, diagnostics: &mut Vec<String>) -> Option<Skill> {
    let text = fs::read_to_string(dir.join("SKILL.md")).ok()?;
    let dir_name = dir
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mut fail = |reason: String| {
        diagnostics.push(format!(
            "error: {} — {reason}",
            dir.join("SKILL.md").display()
        ));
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
