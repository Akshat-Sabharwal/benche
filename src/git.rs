use std::path::Path;
use std::process::Command;

use anyhow::{Context, bail};

#[derive(Clone, Debug)]
pub struct GitCommit {
    pub hash: String,
    pub date: String,
    pub author: String,
    pub subject: String,
}

pub(super) fn read(root: &Path) -> anyhow::Result<Vec<GitCommit>> {
    if !root
        .join(".git")
        .symlink_metadata()
        .is_ok_and(|meta| meta.is_dir())
    {
        bail!("no .git entry in {}", root.display());
    }
    let run = |args: &[&str]| -> anyhow::Result<std::process::Output> {
        let mut command = Command::new("git");
        command.current_dir(root).arg("--git-dir=.git").args(args);
        for (key, _) in std::env::vars_os() {
            if key.to_string_lossy().starts_with("GIT_") {
                command.env_remove(key);
            }
        }
        command
            .env("GIT_PAGER", "cat")
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_NO_LAZY_FETCH", "1")
            .env("GIT_OPTIONAL_LOCKS", "0")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1");
        command.output().context("failed to run git")
    };
    let head = run(&["rev-parse", "--verify", "--quiet", "HEAD"])?;
    if !head.status.success() {
        let symbolic = run(&["symbolic-ref", "-q", "HEAD"])?;
        if symbolic.status.success() {
            let reference = String::from_utf8_lossy(&symbolic.stdout);
            let exists = run(&["show-ref", "--verify", "--quiet", reference.trim()])?;
            if exists.status.code() == Some(1) {
                return Ok(Vec::new());
            }
        }
        bail!(
            "cannot read Git HEAD in {}: {}",
            root.display(),
            String::from_utf8_lossy(&head.stderr).trim()
        );
    }
    let output = run(&[
        "--no-pager",
        "-c",
        "log.showSignature=false",
        "log",
        "-100",
        "--no-show-signature",
        "--no-notes",
        "--no-patch",
        "--no-decorate",
        "--format=%h%x00%ad%x00%an%x00%s%x00",
        "--date=short",
        "-z",
        "HEAD",
        "--",
    ])?;
    if !output.status.success() {
        bail!(
            "cannot read Git history in {}: {}",
            root.display(),
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    let mut fields = output.stdout.split(|b| *b == 0);
    let mut commits = Vec::new();
    while let Some(hash) = fields.next() {
        if hash.is_empty() {
            continue;
        }
        let mut next = || {
            fields
                .next()
                .context("incomplete Git history output")
                .map(|v| String::from_utf8_lossy(v).into_owned())
        };
        commits.push(GitCommit {
            hash: String::from_utf8_lossy(hash).into_owned(),
            date: next()?,
            author: next()?,
            subject: next()?,
        });
    }
    Ok(commits)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    fn git(root: &Path, args: &[&str]) {
        let status = Command::new("git")
            .current_dir(root)
            .args(args)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .status()
            .unwrap();
        assert!(status.success());
    }

    #[test]
    fn reads_history_and_unborn_branch() {
        let dir = tempfile::tempdir().unwrap();
        git(dir.path(), &["init", "-q"]);
        assert!(read(dir.path()).unwrap().is_empty());
        git(
            dir.path(),
            &[
                "-c",
                "user.name=Test Author",
                "-c",
                "user.email=test@example.com",
                "commit",
                "--allow-empty",
                "-qm",
                "hello world",
            ],
        );
        let commits = read(dir.path()).unwrap();
        assert_eq!(commits.len(), 1);
        assert!(!commits[0].hash.is_empty());
        assert_eq!(commits[0].date.len(), 10);
        assert_eq!(commits[0].author, "Test Author");
        assert_eq!(commits[0].subject, "hello world");
        let child = dir.path().join("child");
        std::fs::create_dir(&child).unwrap();
        assert!(read(&child).unwrap_err().to_string().contains("no .git"));
    }
}
