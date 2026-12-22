//! Stage an approved operation and inspect interrupted operations without replay.
use super::*;
use std::io::Write;

pub fn stage_name(operation: &str) -> Result<String> {
    if operation.len() != 32 || !operation.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(Error::InvalidPath);
    }
    Ok(format!(".xiuer-{operation}.tmp"))
}

pub struct Evidence {
    pub operation: String,
    pub path: String,
    pub parent: String,
    pub original: String,
    pub staged: Option<String>,
    pub before: String,
    pub after: String,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Observation {
    Original,
    Target,
    Review(&'static str),
}

fn matches_stage(parent: &File, temp: &Path, identity: &str, digest: &str) -> Result<File> {
    let file = checked(Some(parent), temp, false)?;
    if platform::identity(&file)?.0 != identity {
        return Err(Error::Conflict);
    }
    let mut data = Vec::new();
    (&file).take(LIMIT as u64 + 1).read_to_end(&mut data)?;
    if data.len() > LIMIT
        || hex(&Sha256::digest(&data)) != digest
        || verify(&file, temp, false)? != identity
    {
        return Err(Error::Conflict);
    }
    Ok(file)
}

impl Scope {
    /// The supervisor commits the intent first. Its callback must durably bind
    /// this exact stage identity before we may replace the target.
    pub fn commit(
        &self,
        patch: &Patch,
        operation: &str,
        record: impl FnOnce(&str) -> Result<()>,
    ) -> Result<String> {
        self.commit_with(patch, operation, record, |file, data| file.write_all(data))
    }

    fn commit_with(
        &self,
        patch: &Patch,
        operation: &str,
        record: impl FnOnce(&str) -> Result<()>,
        write: impl FnOnce(&mut File, &[u8]) -> io::Result<()>,
    ) -> Result<String> {
        let name = stage_name(operation)?;
        self.revalidate(patch)?;
        let target = self.target(&patch.path, false)?;
        let dir = target.parent()?;
        let original = target.file();
        if platform::identity(dir)?.0 != patch.parent_identity
            || platform::identity(original)?.0 != patch.identity
        {
            return Err(Error::Conflict);
        }
        let pin = platform::pin(original, dir, &target.path).map_err(|_| Error::Denied)?;
        let permissions = original.metadata()?.permissions();
        let access = platform::access(original).map_err(|_| Error::Review)?;
        let temp = target.path.with_file_name(name);
        let mut file = platform::stage(dir, &temp)?;
        let staged = verify(&file, &temp, false).map_err(|_| Error::Review)?;
        let result = (|| {
            file.set_permissions(permissions)?;
            if platform::access(&file).ok().as_ref() != Some(&access) {
                return Err(Error::Review);
            }
            write(&mut file, &patch.bytes)?;
            file.sync_all()?;
            platform::sync_parent(dir)?;
            record(&staged)?;
            let candidate = matches_stage(dir, &temp, &staged, &patch.after)?;
            if platform::access(&candidate).ok().as_ref() != Some(&access)
                || platform::access(original).ok().as_ref() != Some(&access)
            {
                return Err(Error::Review);
            }
            self.revalidate(patch)?;
            if verify(dir, target.path.parent().ok_or(Error::Denied)?, true)?
                != patch.parent_identity
            {
                return Err(Error::Conflict);
            }
            Ok(())
        })();
        drop(file);
        // Windows pins each directory without FILE_SHARE_DELETE. Release only
        // the two leaves for the same-directory replacement.
        let mut parents = target.handles;
        parents.pop();
        let dir = parents.last().ok_or(Error::Denied)?;
        #[cfg(windows)]
        drop(pin);
        #[cfg(unix)]
        let _held = pin;
        let result =
            result.and_then(|_| platform::replace(dir, &temp, &target.path).map_err(Error::from));
        if let Err(error) = result {
            // A failed write can leave a partial file. Only remove our own inode.
            if checked(Some(dir), &temp, false)
                .and_then(|f| verify(&f, &temp, false))
                .as_deref()
                != Ok(staged.as_str())
                || platform::discard(dir, &temp).is_err()
            {
                return Err(Error::Review);
            }
            return Err(error);
        }
        platform::sync_parent(dir).map_err(|_| Error::Review)?;
        let doc = self.read(&patch.path).map_err(|_| Error::Review)?;
        if doc.sha256 != patch.after
            || doc.identity != staged
            || doc.parent_identity != patch.parent_identity
        {
            return Err(Error::Review);
        }
        let installed = self.target(&patch.path, false).map_err(|_| Error::Review)?;
        if platform::identity(installed.file())
            .map_err(|_| Error::Review)?
            .0
            != staged
            || platform::access(installed.file()).ok().as_ref() != Some(&access)
        {
            return Err(Error::Review);
        }
        Ok(doc.sha256)
    }

    /// Recovery reads the target and never replays a replacement. The only
    /// cleanup allowed is a matching, single-link stage under the same parent.
    pub fn observe(&self, e: &Evidence) -> Observation {
        let Ok(name) = stage_name(&e.operation) else {
            return Observation::Review("INCOMPLETE");
        };
        let Ok(doc) = self.read(&e.path) else {
            return Observation::Review("UNAVAILABLE");
        };
        if doc.parent_identity != e.parent {
            return Observation::Review("IDENTITY");
        }
        let observed = if doc.identity == e.original {
            if doc.sha256 != e.before {
                return Observation::Review("EDITED");
            }
            Observation::Original
        } else if Some(&doc.identity) == e.staged.as_ref() {
            if doc.sha256 != e.after {
                return Observation::Review("EDITED");
            }
            Observation::Target
        } else {
            return Observation::Review("IDENTITY");
        };
        let Ok(target) = self.target(&e.path, false) else {
            return Observation::Review("UNAVAILABLE");
        };
        let Ok(dir) = target.parent() else {
            return Observation::Review("IDENTITY");
        };
        if platform::identity(dir).map(|v| v.0).ok().as_ref() != Some(&e.parent)
            || platform::identity(target.file()).map(|v| v.0).ok().as_ref() != Some(&doc.identity)
        {
            return Observation::Review("IDENTITY");
        }
        let temp = target.path.with_file_name(name);
        match temp.symlink_metadata() {
            Err(err) if err.kind() == io::ErrorKind::NotFound => observed,
            Ok(_)
                if observed == Observation::Original
                    && e.staged
                        .as_ref()
                        .is_some_and(|id| matches_stage(dir, &temp, id, &e.after).is_ok())
                    && platform::discard(dir, &temp).is_ok() =>
            {
                observed
            }
            _ => Observation::Review("STAGE"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a21_partial_write_then_disk_full_does_not_replace_or_report_a_stage() {
        let root = create_practice().unwrap();
        let scope = Scope::new(&root, &directory_id(&root).unwrap(), "w", "r").unwrap();
        let doc = scope.read("README.md").unwrap();
        let patch = scope
            .propose("README.md", &doc.read_token, "npm start", "npm run dev")
            .unwrap();
        let result = scope.commit_with(
            &patch,
            &"a".repeat(32),
            |_| panic!("no durable stage"),
            |file, bytes| {
                file.write_all(&bytes[..4])?;
                Err(io::ErrorKind::StorageFull.into())
            },
        );
        assert_eq!(result, Err(Error::Io));
        assert_eq!(scope.read("README.md").unwrap().read_token, doc.read_token);
        assert_eq!(fs::read_dir(&root).unwrap().count(), 1);
        fs::remove_dir_all(root).unwrap();
    }
}
