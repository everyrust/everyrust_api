use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, ExitCode, Stdio},
};

use anyhow::{Context, Result, bail};
use minijinja::{Environment, Value, value::Serde};
use serde::Serialize;

/// The app in this folder, or in one above it.
pub struct Project {
    root: PathBuf,
}

/// The files of one command. Nothing is written before all of it is known to work.
#[derive(Default)]
pub struct Changes {
    new: Vec<(PathBuf, String)>,
    changed: Vec<(PathBuf, String)>,
}

impl Project {
    pub fn find() -> Result<Self> {
        let here = std::env::current_dir()?;
        for folder in here.ancestors() {
            let manifest = fs::read_to_string(folder.join("Cargo.toml")).unwrap_or_default();
            if manifest.lines().any(|l| l.starts_with("everyrust_api "))
                && folder.join("src/routes.rs").exists()
            {
                return Ok(Self {
                    root: folder.to_owned(),
                });
            }
        }
        bail!("there is no app here. `everyrust-api new my-api` makes one")
    }

    #[cfg(test)]
    pub fn at(root: &Path) -> Self {
        Self {
            root: root.to_owned(),
        }
    }

    /// Runs a command of the app itself.
    pub fn run(&self, arguments: &[String]) -> Result<ExitCode> {
        let status = Command::new("cargo")
            .args(["run", "--quiet", "--"])
            .args(arguments)
            .current_dir(&self.root)
            .status()
            .context("could not start cargo")?;
        Ok(if status.success() {
            ExitCode::SUCCESS
        } else {
            ExitCode::FAILURE
        })
    }

    pub fn read(&self, path: &str) -> Result<String> {
        fs::read_to_string(self.root.join(path)).with_context(|| format!("could not read {path}"))
    }

    pub fn exists(&self, path: &str) -> bool {
        self.root.join(path).exists()
    }

    /// The names of the files in `migrations`, in order.
    pub fn migrations(&self) -> Result<Vec<String>> {
        let folder = self.root.join("migrations");
        let mut names = Vec::new();
        for file in fs::read_dir(folder).context("could not read the folder migrations")? {
            names.push(file?.file_name().to_string_lossy().into_owned());
        }
        names.sort();
        Ok(names)
    }

    pub fn write(&self, changes: &Changes) -> Result<()> {
        for (path, _) in &changes.new {
            if self.root.join(path).exists() {
                bail!("{} exists already, so nothing was changed", path.display());
            }
        }
        for (what, files) in [("create", &changes.new), ("change", &changes.changed)] {
            for (path, text) in files {
                write(&self.root.join(path), text)?;
                println!("  {what}  {}", path.display());
            }
        }
        let all = changes.new.iter().chain(&changes.changed);
        format(all.map(|(path, _)| self.root.join(path)));
        Ok(())
    }
}

impl Changes {
    pub fn create(&mut self, path: impl Into<PathBuf>, text: String) {
        self.new.push((path.into(), text));
    }

    pub fn change(&mut self, path: impl Into<PathBuf>, text: String) {
        self.changed.push((path.into(), text));
    }
}

pub fn write(path: &Path, text: &str) -> Result<()> {
    if let Some(folder) = path.parent() {
        fs::create_dir_all(folder)?;
    }
    fs::write(path, text).with_context(|| format!("could not write {}", path.display()))
}

/// Formats the Rust files if rustfmt is there. Without it, the code only looks less tidy.
pub fn format(files: impl Iterator<Item = PathBuf>) {
    let files: Vec<PathBuf> = files
        .filter(|path| path.extension().is_some_and(|e| e == "rs"))
        .collect();
    if !files.is_empty() {
        Command::new("rustfmt")
            .args(["--edition", "2024"])
            .args(files)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .ok();
    }
}

/// Fills a template.
pub fn fill(template: &str, values: impl Serialize) -> Result<String> {
    let mut templates = Environment::new();
    templates.set_undefined_behavior(minijinja::UndefinedBehavior::Strict);
    let text = templates
        .render_str(template, Value::from(Serde(values)))
        .context("a template is wrong, which is a bug in everyrust-api")?;
    Ok(text.trim_end().to_owned() + "\n")
}
