use std::{fs, path::PathBuf};
use xiuer_workspace::{Error, Scope, create_practice, directory_id};

struct Project(PathBuf);
impl Project {
    fn new() -> Self {
        Self(create_practice().unwrap())
    }
    fn scope(&self, run: &str) -> Scope {
        Scope::new(&self.0, &directory_id(&self.0).unwrap(), "w", run).unwrap()
    }
}
impl Drop for Project {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

const FILE: &str = "README.md";
const OP: &str = "1234567890abcdef1234567890abcdef";

#[test]
fn a14_invalid_edits_are_distinct_and_cannot_stage_a_file() {
    let p = Project::new();
    let file = p.0.join(FILE);
    let s = p.scope("r");
    let old = s.read(FILE).unwrap().read_token;
    for (text, from, to, reason) in [
        ("abc", "", "a", Error::EmptyText),
        ("aaaa", "aaa", "b", Error::Ambiguous),
        ("aa\nbb\naa", "aa", "b", Error::Ambiguous),
        ("abc", "x", "b", Error::NoMatch),
        ("abc", "a", "a", Error::NoChange),
        ("abc\r\nd\ne", "abc", "a", Error::MixedEol),
        ("abc", "a", "x\r\ny\n", Error::MixedEol),
        ("abc", "a", "a\0b", Error::NotText),
    ] {
        fs::write(&file, text).unwrap();
        let token = s.read(FILE).unwrap().read_token;
        assert_eq!(s.propose(FILE, &token, from, to).err(), Some(reason));
        assert_eq!(fs::read_to_string(&file).unwrap(), text);
    }
    let token = s.read(FILE).unwrap().read_token;
    assert_eq!(
        s.propose(FILE, &old, "abc", "d").err(),
        Some(Error::StaleRead)
    );
    assert_eq!(
        p.scope("next").propose(FILE, &token, "abc", "d").err(),
        Some(Error::StaleRead)
    );
    assert_eq!(
        s.propose(FILE, &token, "a", &"z".repeat(131072)).err(),
        Some(Error::TooLarge)
    );
    for path in [".env", "../README.md", "a/../README.md", "README.md::$DATA"] {
        assert!(s.propose(path, &token, "a", "b").is_err());
    }
    assert_eq!(fs::read_dir(&p.0).unwrap().count(), 1);
}

#[test]
fn exact_preview_matches_verified_bytes_and_keeps_bom_and_crlf() {
    let p = Project::new();
    let file = p.0.join(FILE);
    fs::write(&file, "\u{feff}first\r\nsecond\r\nthird").unwrap();
    let s = p.scope("r");
    let doc = s.read(FILE).unwrap();
    let change = s
        .propose(FILE, &doc.read_token, "second\nthird", "next\nthird")
        .unwrap();
    assert_eq!(change.diff.first_line, 2);
    assert_eq!(change.diff.context_before, ["first"]);
    assert_eq!(change.diff.removed, ["second"]);
    assert_eq!(change.diff.added, ["next"]);
    assert_eq!(change.diff.context_after, ["third"]);
    assert!(!change.diff.new_final_newline);
    let digest = s.commit_practice(&change, OP).unwrap();
    assert_eq!(digest, change.after);
    assert_eq!(s.read(FILE).unwrap().sha256, digest);
    assert_eq!(
        fs::read(&file).unwrap(),
        "\u{feff}first\r\nnext\r\nthird".as_bytes()
    );
    assert_eq!(s.commit_practice(&change, OP), Err(Error::Conflict));
}

#[test]
fn a17_a_replaced_leaf_or_occupied_stage_is_untouched() {
    let p = Project::new();
    let file = p.0.join(FILE);
    let s = p.scope("r");
    let doc = s.read(FILE).unwrap();
    let proposal = s
        .propose(FILE, &doc.read_token, "npm start", "npm run dev")
        .unwrap();
    let occupied = p.0.join(format!(".xiuer-{OP}.tmp"));
    fs::write(&occupied, "outside").unwrap();
    assert!(s.commit_practice(&proposal, OP).is_err());
    assert_eq!(fs::read_to_string(&occupied).unwrap(), "outside");
    fs::remove_file(occupied).unwrap();
    fs::rename(&file, p.0.join("backup")).unwrap();
    fs::write(&file, &doc.text).unwrap();
    assert_eq!(s.commit_practice(&proposal, OP), Err(Error::Conflict));
    assert_eq!(fs::read_to_string(file).unwrap(), doc.text);
}
