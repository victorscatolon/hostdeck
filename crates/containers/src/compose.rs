//! Order of the containers of a Compose project, from the labels that Compose leaves on them.
use crate::wire::{DEPENDS_ON, PROJECT, SERVICE, Summary};
use std::collections::{BTreeMap, BTreeSet, HashMap};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Until {
    Healthy,
    Completed,
}

/// Containers that can be handled at the same time, and what to wait for before the next step.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Step {
    pub ids: Vec<String>,
    /// Containers of this step that the next ones need in a certain state.
    pub until: Vec<(String, Until)>,
}

/// "db:service_healthy:false,cache:service_started:true"
fn depends_on(label: &str) -> impl Iterator<Item = (&str, Option<Until>)> {
    label.split(',').filter_map(|entry| {
        let mut parts = entry.trim().split(':');
        let service = parts.next().filter(|s| !s.is_empty())?;
        let until = match parts.next() {
            Some("service_healthy") => Some(Until::Healthy),
            Some("service_completed_successfully") => Some(Until::Completed),
            _ => None,
        };
        Some((service, until))
    })
}

/// How many services each one has before it. A cycle does not stop the others.
fn depths(services: &BTreeMap<&str, BTreeSet<&str>>) -> HashMap<String, usize> {
    let mut depths = HashMap::new();
    let mut depth = 0;
    while depths.len() < services.len() {
        let pending = || services.iter().filter(|(s, _)| !depths.contains_key(**s));
        let mut next: Vec<_> = pending()
            .filter(|(service, needs)| {
                needs
                    .iter()
                    .all(|n| n == *service || !services.contains_key(n) || depths.contains_key(*n))
            })
            .map(|(s, _)| (*s).to_owned())
            .collect();
        if next.is_empty() {
            next = pending().map(|(s, _)| (*s).to_owned()).collect();
        }
        depths.extend(next.into_iter().map(|s| (s, depth)));
        depth += 1;
    }
    depths
}

/// One list of steps per project, dependencies first. `all` also has the containers that were not
/// asked for: they link the ones that were.
pub(crate) fn plan(ids: &[String], all: &[Summary]) -> Vec<Vec<Step>> {
    let known: HashMap<&str, &Summary> = all.iter().map(|c| (c.id.as_str(), c)).collect();
    let label = |id: &str, key: &str| known.get(id)?.labels.get(key).map(String::as_str);
    let mut projects: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    let mut alone = BTreeSet::new();
    for id in ids {
        match (label(id, PROJECT), label(id, SERVICE)) {
            (Some(project), Some(_)) => {
                projects.entry(project).or_default().insert(id);
            }
            _ => {
                alone.insert(id.clone());
            }
        }
    }
    let mut groups: Vec<Vec<Step>> = alone
        .into_iter()
        .map(|id| {
            vec![Step {
                ids: vec![id],
                until: Vec::new(),
            }]
        })
        .collect();
    for (project, chosen) in projects {
        let mut services: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
        for container in all {
            if label(&container.id, PROJECT) != Some(project) {
                continue;
            }
            if let Some(service) = label(&container.id, SERVICE) {
                let needs = label(&container.id, DEPENDS_ON).unwrap_or_default();
                services
                    .entry(service)
                    .or_default()
                    .extend(depends_on(needs).map(|(s, _)| s));
            }
        }
        let depths = depths(&services);
        let mut steps: BTreeMap<usize, Step> = BTreeMap::new();
        for id in &chosen {
            let depth = label(id, SERVICE).and_then(|s| depths.get(s)).copied();
            let step = steps.entry(depth.unwrap_or(0)).or_default();
            step.ids.push((*id).to_owned());
        }
        for (depth, step) in &mut steps {
            for id in &step.ids {
                let service = label(id, SERVICE);
                step.until.extend(chosen.iter().find_map(|other| {
                    let later = label(other, SERVICE).and_then(|s| depths.get(s)) > Some(depth);
                    let needs = label(other, DEPENDS_ON).unwrap_or_default();
                    let (_, until) = depends_on(needs).find(|(s, _)| Some(*s) == service)?;
                    Some((id.clone(), until.filter(|_| later)?))
                }));
            }
        }
        groups.push(steps.into_values().collect());
    }
    groups
}

#[cfg(test)]
mod tests {
    use super::*;

    fn container(id: &str, service: &str, needs: &str) -> Summary {
        let mut container = Summary::default();
        container.id = id.into();
        container.labels = [(PROJECT, "p"), (SERVICE, service), (DEPENDS_ON, needs)]
            .map(|(k, v)| (k.to_owned(), v.to_owned()))
            .into();
        container
    }

    fn order(ids: &[&str], all: &[Summary]) -> Vec<Vec<Vec<String>>> {
        let ids: Vec<String> = ids.iter().map(|s| (*s).to_owned()).collect();
        plan(&ids, all)
            .into_iter()
            .map(|steps| steps.into_iter().map(|s| s.ids).collect())
            .collect()
    }

    #[test]
    fn dependencies_come_first_even_through_one_not_chosen() {
        let all = [
            container("w", "web", "api:service_healthy:true"),
            container(
                "a",
                "api",
                "db:service_started:false,cache:service_started:false",
            ),
            container("d", "db", ""),
            container("c", "cache", ""),
        ];
        assert_eq!(
            order(&["w", "a", "d", "c"], &all),
            [[vec!["c", "d"], vec!["a"], vec!["w"]]]
        );
        assert_eq!(order(&["w", "d"], &all), [[["d"], ["w"]]]);
        let ids = ["w", "a"].map(String::from);
        let steps = &plan(&ids, &all)[0];
        assert_eq!(steps[0].until, [("a".to_owned(), Until::Healthy)]);
        assert!(steps[1].until.is_empty());
    }

    #[test]
    fn a_cycle_or_an_unknown_container_does_not_stop_anything() {
        let all = [
            container("a", "a", "b,a"),
            container("b", "b", "a"),
            container("c", "c", "a,gone"),
            container("d", "d", ""),
        ];
        assert_eq!(
            order(&["a", "b", "c", "d"], &all),
            [[vec!["d"], vec!["a", "b", "c"]]]
        );
        assert_eq!(order(&["x", "x", "d"], &all), [[["x"]], [["d"]]]);
    }
}
