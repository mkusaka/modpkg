//! Hierarchical progress state from lib/tracker.js. Subsection keys identify
//! operations independently of the display names supplied by the caller.
use indexmap::IndexMap;

#[derive(Default)]
pub struct Tracker {
    sections: IndexMap<String, Section>,
}

#[derive(Default)]
struct Section {
    completed: usize,
    children: IndexMap<String, String>,
}

const MISSING: &str = "Tracker can't be null or undefined";

impl Tracker {
    pub fn add(
        &mut self,
        section: Option<&str>,
        subsection: Option<&str>,
        key: Option<&str>,
    ) -> Result<(), String> {
        let name = section.ok_or(MISSING)?;
        if let Some(label) = subsection {
            let parent = self
                .sections
                .get_mut(name)
                .ok_or_else(|| format!("Parent tracker \"{name}\" does not exist"))?;
            parent
                .children
                .entry(key.unwrap_or(label).to_owned())
                .or_insert_with(|| format!("{name}:{label}"));
        } else if self.sections.contains_key(name) {
            return Err(format!("Tracker \"{name}\" already exists"));
        } else {
            self.sections.insert(name.to_owned(), Section::default());
        }
        Ok(())
    }

    pub fn finish(
        &mut self,
        section: Option<&str>,
        subsection: Option<&str>,
        key: Option<&str>,
    ) -> Result<(), String> {
        let name = section.ok_or(MISSING)?;
        let parent = self
            .sections
            .get_mut(name)
            .ok_or_else(|| format!("Tracker \"{name}\" does not exist"))?;
        if let Some(label) = subsection {
            if parent.children.shift_remove(key.unwrap_or(label)).is_some() {
                parent.completed += 1;
            }
        } else {
            self.sections.shift_remove(name);
        }
        Ok(())
    }

    /// Number of finished operations and total operations registered so far.
    pub fn progress(&self, section: &str) -> Option<(usize, usize)> {
        let parent = self.sections.get(section)?;
        Some((parent.completed, parent.completed + parent.children.len()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROOT: Option<&str> = Some("testTracker");
    const SUB: Option<&str> = Some("subTracker");
    const KEY: Option<&str> = Some("subTracker.key");

    #[test]
    fn with_progress() {
        let mut tr = Tracker::default();
        tr.add(ROOT, None, None).unwrap();
        assert_eq!(tr.progress("testTracker"), Some((0, 0)));
        tr.finish(ROOT, None, None).unwrap();
        assert_eq!(tr.progress("testTracker"), None);
        assert_eq!(tr.add(None, None, None).unwrap_err(), MISSING);
    }

    #[test]
    fn adds_tracker() {
        let mut tr = Tracker::default();
        assert_eq!(tr.add(None, None, None).unwrap_err(), MISSING);
        assert_eq!(
            tr.add(ROOT, SUB, None).unwrap_err(),
            "Parent tracker \"testTracker\" does not exist"
        );
        tr.add(ROOT, None, None).unwrap();
        assert_eq!(
            tr.add(ROOT, None, None).unwrap_err(),
            "Tracker \"testTracker\" already exists"
        );
        tr.add(ROOT, SUB, None).unwrap();
        tr.add(ROOT, SUB, None).unwrap();
        tr.add(ROOT, Some("subTracker.name"), KEY).unwrap();
        assert_eq!(tr.progress("testTracker"), Some((0, 2)));
        let children = &tr.sections["testTracker"].children;
        assert_eq!(children["subTracker.key"], "testTracker:subTracker.name");
    }

    #[test]
    fn finishes_tracker() {
        let mut tr = Tracker::default();
        assert_eq!(tr.finish(None, None, None).unwrap_err(), MISSING);
        assert_eq!(
            tr.finish(ROOT, None, None).unwrap_err(),
            "Tracker \"testTracker\" does not exist"
        );
        for key in [None, KEY] {
            tr.add(ROOT, None, None).unwrap();
            tr.add(ROOT, SUB, key).unwrap();
            tr.finish(ROOT, Some("unknown"), None).unwrap();
            assert_eq!(tr.progress("testTracker"), Some((0, 1)));
            tr.finish(ROOT, SUB, key).unwrap();
            assert_eq!(tr.progress("testTracker"), Some((1, 1)));
            tr.finish(ROOT, None, None).unwrap();
        }
        tr.add(ROOT, None, None).unwrap();
        tr.add(ROOT, SUB, None).unwrap();
        tr.add(Some("second"), None, None).unwrap();
        tr.finish(ROOT, None, None).unwrap();
        tr.finish(Some("second"), None, None).unwrap();
        assert!(tr.sections.is_empty());
    }
}
