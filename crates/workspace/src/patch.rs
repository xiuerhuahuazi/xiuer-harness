//! T07 is limited to new, private practice directories. The harness must also
//! have a matching creation record and a one-shot approval before committing.
use super::*;
use std::io::Write;

const PREFIX: &str = "xiuer-practice-";
pub fn create_practice() -> Result<PathBuf> {
    let mut bytes = [0; 16];
    getrandom::fill(&mut bytes).map_err(|_| Error::Io)?;
    let path = std::env::temp_dir()
        .canonicalize()?
        .join(format!("{PREFIX}{}", hex(&bytes)));
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        fs::DirBuilder::new().mode(0o700).create(&path)?;
    }
    #[cfg(windows)]
    fs::create_dir(&path)?;
    let mut file = File::create_new(path.join("README.md"))?;
    file.write_all("## 启动\nnpm start\n".as_bytes())?;
    file.sync_all()?;
    Ok(path)
}

pub fn is_practice(path: &Path) -> bool {
    let Some(name) = path
        .file_name()
        .and_then(|n| n.to_str())
        .and_then(|n| n.strip_prefix(PREFIX))
    else {
        return false;
    };
    name.len() == 32
        && name.bytes().all(|b| b.is_ascii_hexdigit())
        && std::env::temp_dir()
            .canonicalize()
            .is_ok_and(|temp| path.parent() == Some(&temp))
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Diff {
    pub first_line: usize,
    pub context_before: Vec<String>,
    pub removed: Vec<String>,
    pub added: Vec<String>,
    pub context_after: Vec<String>,
    pub old_final_newline: bool,
    pub new_final_newline: bool,
}

fn diff(before: &str, after: &str) -> Diff {
    // A patch is a single contiguous replacement. Strip only the identical
    // prefix/suffix of complete lines, keeping line endings significant.
    let a: Vec<_> = before.split_inclusive('\n').collect();
    let b: Vec<_> = after.split_inclusive('\n').collect();
    let first = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let last = a[first..]
        .iter()
        .rev()
        .zip(b[first..].iter().rev())
        .take_while(|(x, y)| x == y)
        .count();
    let lines = |part: &[&str]| {
        part.iter()
            .map(|line| line.trim_end_matches('\n').to_owned())
            .collect()
    };
    Diff {
        first_line: first + 1,
        context_before: lines(&a[first.saturating_sub(3)..first]),
        removed: lines(&a[first..a.len() - last]),
        added: lines(&b[first..b.len() - last]),
        context_after: lines(&a[a.len() - last..a.len() - last + last.min(3)]),
        old_final_newline: before.ends_with('\n'),
        new_final_newline: after.ends_with('\n'),
    }
}

fn normalize(text: &str) -> Result<(String, bool)> {
    if text
        .chars()
        .any(|c| c.is_control() && !matches!(c, '\t' | '\n' | '\r'))
    {
        return Err(Error::NotText);
    }
    let crlf = text.contains("\r\n");
    let stripped = text.replace("\r\n", "");
    if stripped.contains('\r') || crlf && stripped.contains('\n') {
        return Err(Error::MixedEol);
    }
    Ok((text.replace("\r\n", "\n"), crlf))
}

pub struct Patch {
    pub path: String,
    pub identity: String,
    pub before: String,
    pub after: String,
    pub diff: Diff,
    token: String,
    bytes: Vec<u8>,
}

impl Scope {
    pub fn propose(&self, path: &str, token: &str, old: &str, new: &str) -> Result<Patch> {
        if !is_practice(&self.root) {
            return Err(Error::Denied);
        }
        validate(path, false)?;
        if old.is_empty() {
            return Err(Error::EmptyText);
        }
        let doc = self.read(path)?;
        if token != doc.read_token {
            return Err(Error::StaleRead);
        }
        if doc.readonly {
            return Err(Error::Denied);
        }
        let (before, crlf) = normalize(&doc.text)?;
        let old = normalize(old)?.0;
        let new = normalize(new)?.0;
        if old == new {
            return Err(Error::NoChange);
        }
        let start = before.find(&old).ok_or(Error::NoMatch)?;
        // Advance one scalar, not old.len(), so overlapping occurrences count.
        let next = start + old.chars().next().unwrap().len_utf8();
        if before[next..].contains(&old) {
            return Err(Error::Ambiguous);
        }
        let after = before.replacen(&old, &new, 1);
        let mut bytes = if doc.bom {
            vec![0xef, 0xbb, 0xbf]
        } else {
            vec![]
        };
        if crlf {
            bytes.extend_from_slice(after.replace('\n', "\r\n").as_bytes());
        } else {
            bytes.extend_from_slice(after.as_bytes());
        }
        if bytes.len() > LIMIT {
            return Err(Error::TooLarge);
        }
        Ok(Patch {
            path: path.into(),
            identity: doc.identity,
            before: doc.sha256,
            after: hex(&Sha256::digest(&bytes)),
            diff: diff(&before, &after),
            token: doc.read_token,
            bytes,
        })
    }

    pub fn revalidate(&self, patch: &Patch) -> Result<()> {
        if !is_practice(&self.root) {
            return Err(Error::Denied);
        }
        let doc = self.read(&patch.path).map_err(|_| Error::Conflict)?;
        if doc.read_token != patch.token
            || doc.identity != patch.identity
            || doc.sha256 != patch.before
        {
            return Err(Error::Conflict);
        }
        if doc.readonly {
            return Err(Error::Denied);
        }
        Ok(())
    }

    /// Only called after the serial decision queue has persisted a test intent.
    pub fn commit_practice(&self, patch: &Patch, op: &str) -> Result<String> {
        if op.len() != 32 || !op.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(Error::InvalidPath);
        }
        self.revalidate(patch)?;
        let target = self.target(&patch.path, false)?;
        let parent = target.path.parent().ok_or(Error::Denied)?;
        let temp = parent.join(format!(".xiuer-{op}.tmp"));
        let permissions = target.file().metadata()?.permissions();
        let directory = target.handles.iter().rev().nth(1).ok_or(Error::Denied)?;
        let mut file = platform::stage(directory, &temp)?;
        let staged = platform::identity(&file)?.0;
        let stage = (|| {
            file.write_all(&patch.bytes)?;
            file.set_permissions(permissions)?;
            file.sync_all()?;
            if verify(&file, &temp, false)? != staged {
                return Err(Error::Conflict);
            }
            Ok(())
        })();
        drop(file);
        let path = target.path.clone();
        // Windows excludes FILE_SHARE_DELETE while checking the file. Keep all
        // parent handles pinned and release only this leaf before replacement.
        let mut parents = target.handles;
        parents.pop();
        let directory = parents.last().ok_or(Error::Denied)?;
        let replace = stage.and_then(|_| {
            self.revalidate(patch)?;
            if platform::identity(&checked(parents.last(), &temp, false)?)?.0 != staged {
                return Err(Error::Conflict);
            }
            platform::replace(directory, &temp, &path)?;
            Ok(())
        });
        if let Err(error) = replace {
            if checked(parents.last(), &temp, false)
                .and_then(|f| Ok(platform::identity(&f)?.0))
                .is_ok_and(|id| id == staged)
            {
                let _ = platform::discard(directory, &temp);
            }
            return Err(error);
        }
        let result = self.read(&patch.path).map_err(|_| Error::Review)?;
        if result.sha256 != patch.after || result.identity != staged {
            return Err(Error::Review);
        }
        Ok(result.sha256)
    }
}
