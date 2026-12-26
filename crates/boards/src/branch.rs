//! Starts the work on a card in a repository of this computer. The name comes from the title of the card, which
//! anyone may have written: it only goes to git as an argument, and only if git itself accepts it as a branch.
use portopus_core::boards::BranchStart;
use portopus_core::{Error, ErrorCode, Result};
use std::path::Path;
use std::process::{Output, Stdio};

async fn run(folder: &Path, args: &[&str]) -> Result<Output> {
    let mut command = tokio::process::Command::new("git");
    command
        .arg("-C")
        .arg(folder)
        .args(args)
        .env("LC_ALL", "C")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .stdin(Stdio::null());
    #[cfg(windows)]
    {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command.output().await.map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => {
            Error::new(ErrorCode::Unsupported, "git was not found on this computer")
        }
        _ => Error::from(e),
    })
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).trim().to_owned()
}

async fn git(folder: &Path, args: &[&str]) -> Result<String> {
    let output = run(folder, args).await?;
    if output.status.success() {
        return Ok(text(&output.stdout));
    }
    Err(Error::new(ErrorCode::Conflict, text(&output.stderr)))
}

async fn accepts(folder: &Path, args: &[&str]) -> Result<bool> {
    Ok(run(folder, args).await?.status.success())
}

/// Goes to the branch, creating it from where the repository is if there is none.
pub async fn start(folder: &Path, name: &str) -> Result<BranchStart> {
    if !tokio::fs::metadata(folder).await.is_ok_and(|m| m.is_dir()) {
        return Err(Error::not_found("folder"));
    }
    if !accepts(folder, &["rev-parse", "--is-inside-work-tree"]).await? {
        return Err(Error::invalid("the folder is not a git repository"));
    }
    let local = format!("refs/heads/{name}");
    if name.starts_with('-') || !accepts(folder, &["check-ref-format", &local]).await? {
        return Err(Error::invalid("git does not accept this name for a branch"));
    }
    // Fails with no branch, as in the middle of a rebase.
    let current = run(folder, &["symbolic-ref", "--quiet", "HEAD"]).await?;
    if text(&current.stdout) == local {
        return Ok(BranchStart::Current);
    }
    // A new file goes along to any branch, and git refuses to write over it.
    let changes = git(folder, &["status", "--porcelain", "--untracked-files=no"]).await?;
    if !changes.is_empty() {
        let files = u32::try_from(changes.lines().count()).unwrap_or(u32::MAX);
        return Ok(BranchStart::Dirty { files });
    }
    if accepts(folder, &["show-ref", "--verify", "--quiet", &local]).await? {
        git(folder, &["checkout", name, "--"]).await?;
        return Ok(BranchStart::Switched);
    }
    let pattern = format!("refs/remotes/*/{name}");
    let format = "--format=%(refname:short)";
    let remotes = git(folder, &["for-each-ref", format, &pattern]).await?;
    if let Some(remote) = remotes.lines().next() {
        git(folder, &["checkout", "-b", name, "--track", remote]).await?;
        return Ok(BranchStart::Switched);
    }
    git(folder, &["checkout", "--no-track", "-b", name]).await?;
    Ok(BranchStart::Created)
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn repository() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        let at = dir.path();
        git(at, &["init", "--quiet"]).await.unwrap();
        for (key, value) in [
            ("user.name", "Test"),
            ("user.email", "test@example.com"),
            ("commit.gpgsign", "false"),
            ("core.hooksPath", "none"),
        ] {
            git(at, &["config", key, value]).await.unwrap();
        }
        std::fs::write(at.join("a.txt"), "one").unwrap();
        git(at, &["add", "a.txt"]).await.unwrap();
        git(at, &["commit", "--quiet", "-m", "one"]).await.unwrap();
        git(at, &["checkout", "--quiet", "-b", "base"])
            .await
            .unwrap();
        dir
    }

    #[tokio::test]
    async fn creates_once_and_then_goes_back_to_it() {
        let dir = repository().await;
        let at = dir.path();
        let name = "feature/AB-1-página";
        assert_eq!(start(at, name).await.unwrap(), BranchStart::Created);
        assert_eq!(start(at, name).await.unwrap(), BranchStart::Current);
        git(at, &["checkout", "--quiet", "base"]).await.unwrap();
        // A new file is not in the way.
        std::fs::write(at.join("new.txt"), "x").unwrap();
        assert_eq!(start(at, name).await.unwrap(), BranchStart::Switched);
    }

    #[tokio::test]
    async fn changes_that_were_not_committed_stop_it() {
        let dir = repository().await;
        let at = dir.path();
        std::fs::write(at.join("a.txt"), "two").unwrap();
        let found = start(at, "feature/x").await.unwrap();
        assert_eq!(found, BranchStart::Dirty { files: 1 });
        let branch = git(at, &["symbolic-ref", "--short", "HEAD"]).await.unwrap();
        assert_eq!(branch, "base");
        assert_eq!(std::fs::read_to_string(at.join("a.txt")).unwrap(), "two");
    }

    #[tokio::test]
    async fn follows_the_branch_of_the_remote() {
        let origin = repository().await;
        git(origin.path(), &["branch", "feature/x"]).await.unwrap();
        let dir = repository().await;
        let at = dir.path();
        let url = origin.path().to_string_lossy();
        git(at, &["remote", "add", "origin", &url]).await.unwrap();
        git(at, &["fetch", "--quiet", "origin"]).await.unwrap();
        assert_eq!(start(at, "feature/x").await.unwrap(), BranchStart::Switched);
        let upstream = git(at, &["rev-parse", "--abbrev-ref", "@{upstream}"]).await;
        assert_eq!(upstream.unwrap(), "origin/feature/x");
    }

    #[tokio::test]
    async fn refuses_what_is_not_a_name_or_a_repository() {
        let dir = repository().await;
        for name in [
            "-f", "--orphan", "a b", "a..b", "", "@{-1}", "x~1", "a.lock",
        ] {
            let refused = start(dir.path(), name).await.unwrap_err();
            assert_eq!(refused.code, ErrorCode::InvalidInput, "{name}");
        }
        let missing = start(&dir.path().join("nowhere"), "x").await.unwrap_err();
        assert_eq!(missing.code, ErrorCode::NotFound);
    }
}
