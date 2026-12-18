//! Analyst partitions are checked against the current source, before any merge intent.
use crate::bots::work::{Source, WorkItemRef};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Citation {
    pub story: String,
    /// One-based position in the source story's acceptance criteria.
    pub index: usize,
    pub text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Subtask {
    /// The owner used by native.worker.workspace.
    pub owner: String,
    pub criteria: Vec<Citation>,
}

type Criteria = BTreeMap<String, Vec<String>>;

pub(super) fn check_work_item(
    project: &Path,
    item: Option<&WorkItemRef>,
    subtasks: &[Subtask],
    integrating_owner: &str,
) -> Result<(), String> {
    let Some(item) = item.filter(|item| matches!(item.source, Source::Story | Source::Plan)) else {
        return if subtasks.is_empty() {
            Ok(())
        } else {
            Err("criterion coverage requires a story or plan work_item".into())
        };
    };
    let owner = crate::progress::resolve_owning_project(Some(
        project.to_str().ok_or("coverage project requires UTF-8")?,
    ))?;
    let project = owner.to_str().ok_or("coverage project requires UTF-8")?;
    let backend = crate::stories::story_backend_for(project)?;
    let stories = if item.source == Source::Story {
        let story = backend.require_unarchived_story(&item.id)?;
        backend.require_unarchived_plan(&story.plan_id)?;
        vec![story]
    } else {
        backend.require_unarchived_plan(&item.id)?;
        backend
            .list_stories(&item.id)?
            .into_iter()
            .filter(|story| !story.archived)
            .collect()
    };
    let criteria = stories
        .into_iter()
        .map(|story| (story.id, story.criteria))
        .collect();
    check(&criteria, subtasks, integrating_owner)
}

fn check(criteria: &Criteria, subtasks: &[Subtask], integrating_owner: &str) -> Result<(), String> {
    if criteria.is_empty() || criteria.values().any(Vec::is_empty) {
        return Err("criterion coverage requires nonempty source criteria".into());
    }
    let mut owners = BTreeSet::new();
    let mut covered = BTreeSet::new();
    for subtask in subtasks {
        if subtask.owner.trim().is_empty()
            || !owners.insert(subtask.owner.as_str())
            || subtask.criteria.is_empty()
        {
            return Err("criterion coverage requires unique nonempty owners with citations".into());
        }
        for citation in &subtask.criteria {
            let expected = criteria.get(&citation.story).and_then(|texts| {
                citation
                    .index
                    .checked_sub(1)
                    .and_then(|index| texts.get(index))
            });
            if expected != Some(&citation.text) {
                return Err(format!(
                    "criterion {}#{} is unknown or not verbatim",
                    citation.story, citation.index
                ));
            }
            if !covered.insert((citation.story.as_str(), citation.index)) {
                return Err(format!(
                    "criterion {}#{} is covered twice",
                    citation.story, citation.index
                ));
            }
        }
    }
    for (story, texts) in criteria {
        for index in 1..=texts.len() {
            if !covered.contains(&(story.as_str(), index)) {
                return Err(format!("criterion {story}#{index} is uncovered"));
            }
        }
    }
    if !owners.contains(integrating_owner) {
        return Err("integrating worker is absent from the analyst partition".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    // Catches missing/duplicate coverage, paraphrases, invalid indices and cross-story
    // collisions reaching a merge; duplicate source text still has distinct indices.
    #[test]
    fn analyst_coverage_requires_an_exact_partition() {
        let criteria = BTreeMap::from([
            (
                "story-a".into(),
                vec!["Same text".into(), "Same text".into()],
            ),
            ("story-b".into(), vec!["Other criterion".into()]),
        ]);
        let cite = |story: &str, index, text: &str| Citation {
            story: story.into(),
            index,
            text: text.into(),
        };
        let valid = vec![
            Subtask {
                owner: "first".into(),
                criteria: vec![cite("story-a", 1, "Same text")],
            },
            Subtask {
                owner: "second".into(),
                criteria: vec![
                    cite("story-a", 2, "Same text"),
                    cite("story-b", 1, "Other criterion"),
                ],
            },
        ];
        let mut results = vec![check(&criteria, &valid, "first").err()];
        let mut missing = valid.clone();
        missing[1].criteria.pop();
        results.push(check(&criteria, &missing, "first").err());
        let mut duplicate = valid.clone();
        duplicate[1].criteria.push(valid[0].criteria[0].clone());
        results.push(check(&criteria, &duplicate, "first").err());
        for citation in [
            cite("story-a", 1, "Paraphrased"),
            cite("story-a", 0, "Same text"),
            cite("story-a", 3, "Same text"),
            cite("unknown", 1, "Same text"),
        ] {
            let mut changed = valid.clone();
            changed[0].criteria[0] = citation;
            results.push(check(&criteria, &changed, "first").err());
        }
        results.push(check(&criteria, &valid, "unassigned").err());
        let mut duplicate_owner = valid.clone();
        duplicate_owner[1].owner = "first".into();
        results.push(check(&criteria, &duplicate_owner, "first").err());
        results.push(check(&criteria, &[], "first").err());
        results.push(check(&BTreeMap::new(), &valid, "first").err());
        assert_eq!(
            results,
            vec![
                None,
                Some("criterion story-b#1 is uncovered".into()),
                Some("criterion story-a#1 is covered twice".into()),
                Some("criterion story-a#1 is unknown or not verbatim".into()),
                Some("criterion story-a#0 is unknown or not verbatim".into()),
                Some("criterion story-a#3 is unknown or not verbatim".into()),
                Some("criterion unknown#1 is unknown or not verbatim".into()),
                Some("integrating worker is absent from the analyst partition".into()),
                Some("criterion coverage requires unique nonempty owners with citations".into()),
                Some("criterion story-a#1 is uncovered".into()),
                Some("criterion coverage requires nonempty source criteria".into()),
            ]
        );
    }
}
