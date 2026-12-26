//! The way of a card through a workflow that only tells the next steps of where the card is.
use async_trait::async_trait;
use portopus_core::boards::*;
use portopus_core::{Error, ErrorCode, Result};
use std::cmp::Reverse;
use std::collections::{BTreeMap, BinaryHeap, HashSet};

/// A workflow that sends the card back and forth must not keep it moving forever.
const MAX_STEPS: usize = 12;

/// Steps known from each status, for cards of one project and type. They are read from any card in
/// that status, so a condition may still refuse one of them for a certain card.
#[derive(Debug, Clone, Default)]
pub struct Workflow {
    steps: BTreeMap<String, Vec<CardTransition>>,
}

impl Workflow {
    pub fn learn(&mut self, status_id: &str, steps: Vec<CardTransition>) {
        self.steps.insert(status_id.to_owned(), steps);
    }

    pub fn knows(&self, status_id: &str) -> bool {
        self.steps.contains_key(status_id)
    }

    /// Fewest conclusions on the way, then fewest steps, then fewest fields to fill in. `None` when
    /// no known way gets to one of the targets.
    pub fn path(&self, from: &str, targets: &[String]) -> Option<Vec<CardTransition>> {
        let mut queue = BinaryHeap::from([Reverse(((0, 0, 0), from.to_owned()))]);
        // Status → previous status and position of the step in it.
        let mut came: BTreeMap<String, (Cost, String, usize)> = BTreeMap::new();
        let mut closed = HashSet::new();
        while let Some(Reverse((cost, status))) = queue.pop() {
            if !closed.insert(status.clone()) {
                continue;
            }
            if targets.contains(&status) {
                return Some(self.trace(from, status, &came));
            }
            for (i, step) in self.steps.get(&status).into_iter().flatten().enumerate() {
                let to = &step.to.id;
                let done = step.to.category == StatusCategory::Done && !targets.contains(to);
                let fields = step.fields.iter().filter(|f| f.required).count();
                let next = (cost.0 + usize::from(done), cost.1 + 1, cost.2 + fields);
                let better = came.get(to).is_none_or(|(old, _, _)| next < *old);
                if better && !closed.contains(to) {
                    came.insert(to.clone(), (next, status.clone(), i));
                    queue.push(Reverse((next, to.clone())));
                }
            }
        }
        None
    }

    fn trace(
        &self,
        from: &str,
        mut status: String,
        came: &BTreeMap<String, (Cost, String, usize)>,
    ) -> Vec<CardTransition> {
        let mut path = Vec::new();
        while status != from {
            let Some((_, previous, i)) = came.get(&status) else {
                break;
            };
            path.extend(self.steps.get(previous).and_then(|s| s.get(*i)).cloned());
            status.clone_from(previous);
        }
        path.reverse();
        path
    }

    pub fn plan(&self, from: &str, targets: &[String]) -> MovePlan {
        match self.path(from, targets) {
            Some(steps) => MovePlan {
                through_done: passes_done(&steps, targets).is_some(),
                complete: true,
                steps,
                options: Vec::new(),
            },
            None => MovePlan {
                options: self.steps.get(from).cloned().unwrap_or_default(),
                ..MovePlan::default()
            },
        }
    }
}

type Cost = (usize, usize, usize);

/// First conclusion that is not where the card is going. A step chosen by hand may end in one.
fn passes_done<'a>(steps: &'a [CardTransition], targets: &[String]) -> Option<&'a CardStatus> {
    steps
        .iter()
        .map(|s| &s.to)
        .find(|s| s.category == StatusCategory::Done && !targets.contains(&s.id))
}

/// One card being moved.
#[async_trait]
pub trait Walker: Send + Sync {
    async fn status(&self) -> Result<CardStatus>;
    /// Steps this card can take now.
    async fn steps(&self) -> Result<Vec<CardTransition>>;
    async fn take(&self, step: &CardTransition, fields: &CardFieldValues) -> Result<()>;
}

#[derive(Debug, Default)]
pub struct Walked {
    pub steps: Vec<CardTransition>,
    pub stop: Option<MoveStop>,
}

/// Takes the card to one of the targets, a step at a time. An error is only returned if nothing was
/// changed. The steps are read again from the card before each one: `workflow` is only a map.
pub async fn walk(
    card: &dyn Walker,
    workflow: &mut Workflow,
    targets: &[String],
    request: &MoveRequest,
) -> Result<Walked> {
    let mut walked = Walked::default();
    let mut next_id = request.next_id.as_deref();
    match advance(card, workflow, targets, request, &mut next_id, &mut walked).await {
        Ok(stop) => walked.stop = stop,
        Err(error) if walked.steps.is_empty() => return Err(error),
        Err(error) => walked.stop = Some(MoveStop::Failed { error }),
    }
    Ok(walked)
}

async fn advance(
    card: &dyn Walker,
    workflow: &mut Workflow,
    targets: &[String],
    request: &MoveRequest,
    next_id: &mut Option<&str>,
    walked: &mut Walked,
) -> Result<Option<MoveStop>> {
    let mut status = card.status().await?;
    let mut seen = HashSet::new();
    while !targets.contains(&status.id) {
        if walked.steps.len() >= MAX_STEPS || !seen.insert(status.id.clone()) {
            return Err(Error::new(
                ErrorCode::Conflict,
                "the workflow brought the card back to a status it had left",
            ));
        }
        let options = card.steps().await?;
        workflow.learn(&status.id, options.clone());
        let path = match next_id.take() {
            Some(id) => options.iter().find(|s| s.id == id).map(|s| vec![s.clone()]),
            None => workflow.path(&status.id, targets),
        };
        let Some(path) = path else {
            return Ok(Some(MoveStop::Choose { options }));
        };
        if let Some(done) = passes_done(&path, targets).filter(|_| !request.allow_done) {
            return Ok(Some(MoveStop::ConfirmDone {
                status: done.clone(),
            }));
        }
        let Some(step) = path.into_iter().next() else {
            return Ok(Some(MoveStop::Choose { options }));
        };
        let missing = |f: &CardField| f.required && !request.fields.contains_key(&f.id);
        if step.fields.iter().any(missing) {
            return Ok(Some(MoveStop::Fields { transition: step }));
        }
        let taken = card.take(&step, &request.fields).await;
        // The answer may be lost after the server moved the card, and a rule may move it further.
        let now = match (taken, card.status().await) {
            (Ok(()), Ok(now)) => now,
            (Ok(()), Err(e)) => {
                walked.steps.push(step);
                return Err(e);
            }
            (Err(_), Ok(now)) if now.id != status.id => now,
            (Err(e), _) => return Err(e),
        };
        walked.steps.push(step);
        status = now;
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    fn status(id: &str) -> CardStatus {
        CardStatus {
            id: id.into(),
            name: id.into(),
            category: if id.starts_with("done") {
                StatusCategory::Done
            } else {
                StatusCategory::Doing
            },
        }
    }

    fn step(from: &str, to: &str) -> CardTransition {
        CardTransition {
            id: format!("{from}>{to}"),
            name: to.into(),
            to: status(to),
            fields: Vec::new(),
        }
    }

    fn with_field(mut step: CardTransition) -> CardTransition {
        step.fields.push(CardField {
            id: "resolution".into(),
            required: true,
            ..CardField::default()
        });
        step
    }

    fn workflow(steps: &[(&str, &[&str])]) -> Workflow {
        let mut w = Workflow::default();
        for (from, to) in steps {
            w.learn(from, to.iter().map(|to| step(from, to)).collect());
        }
        w
    }

    fn names(steps: &[CardTransition]) -> Vec<&str> {
        steps.iter().map(|s| s.to.id.as_str()).collect()
    }

    fn ids(ids: &[&str]) -> Vec<String> {
        ids.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn finds_the_shortest_way_and_avoids_conclusions() {
        let w = workflow(&[
            ("todo", &["doing", "done"]),
            ("doing", &["review"]),
            ("review", &["test", "doing"]),
            ("done", &["test"]),
        ]);
        let plan = w.plan("todo", &ids(&["test"]));
        assert_eq!(names(&plan.steps), ["doing", "review", "test"]);
        assert!(plan.complete && !plan.through_done);
        // Ending in a conclusion is not passing through it.
        let plan = w.plan("todo", &ids(&["done"]));
        assert_eq!(names(&plan.steps), ["done"]);
        assert!(!plan.through_done);
        assert!(w.plan("todo", &ids(&["todo"])).steps.is_empty());
    }

    #[test]
    fn says_when_the_only_way_goes_through_a_conclusion() {
        let w = workflow(&[("todo", &["done"]), ("done", &["reopened"])]);
        let plan = w.plan("todo", &ids(&["reopened"]));
        assert!(plan.complete && plan.through_done);
    }

    #[test]
    fn offers_the_next_steps_when_the_way_is_unknown() {
        let w = workflow(&[("todo", &["doing"])]);
        let plan = w.plan("todo", &ids(&["review"]));
        assert!(!plan.complete && plan.steps.is_empty());
        assert_eq!(names(&plan.options), ["doing"]);
    }

    /// A card in a workflow. `refuse` fails that step; `lose` takes it, but loses the answer.
    #[derive(Default)]
    struct Fake {
        real: Workflow,
        at: Mutex<String>,
        refuse: &'static str,
        lose: &'static str,
    }

    impl Fake {
        fn new(at: &str, real: Workflow) -> Self {
            Self {
                real,
                at: Mutex::new(at.into()),
                ..Self::default()
            }
        }
        fn at(&self) -> String {
            self.at.lock().unwrap().clone()
        }
    }

    #[async_trait]
    impl Walker for Fake {
        async fn status(&self) -> Result<CardStatus> {
            Ok(status(&self.at()))
        }
        async fn steps(&self) -> Result<Vec<CardTransition>> {
            Ok(self.real.steps.get(&self.at()).cloned().unwrap_or_default())
        }
        async fn take(&self, step: &CardTransition, _: &CardFieldValues) -> Result<()> {
            if step.id == self.refuse {
                return Err(Error::new(ErrorCode::PermissionDenied, "no"));
            }
            *self.at.lock().unwrap() = step.to.id.clone();
            if step.id == self.lose {
                return Err(Error::new(ErrorCode::Timeout, "no answer"));
            }
            Ok(())
        }
    }

    const LINE: &[(&str, &[&str])] = &[
        ("todo", &["doing"]),
        ("doing", &["review", "todo"]),
        ("review", &["test"]),
    ];

    #[tokio::test]
    async fn walks_to_the_column() {
        let card = Fake::new("todo", workflow(LINE));
        let mut map = workflow(LINE);
        let request = MoveRequest::default();
        let walked = walk(&card, &mut map, &ids(&["test"]), &request)
            .await
            .unwrap();
        assert_eq!(names(&walked.steps), ["doing", "review", "test"]);
        assert!(walked.stop.is_none());
        assert_eq!(card.at(), "test");
        // Already there: nothing to do.
        let walked = walk(&card, &mut map, &ids(&["test"]), &request)
            .await
            .unwrap();
        assert!(walked.steps.is_empty() && walked.stop.is_none());
    }

    #[tokio::test]
    async fn a_refusal_in_the_middle_keeps_what_was_done() {
        let card = Fake {
            refuse: "review>test",
            ..Fake::new("todo", workflow(LINE))
        };
        let request = MoveRequest::default();
        let walked = walk(&card, &mut workflow(LINE), &ids(&["test"]), &request)
            .await
            .unwrap();
        assert_eq!(names(&walked.steps), ["doing", "review"]);
        assert!(matches!(walked.stop, Some(MoveStop::Failed { .. })));
        // On the first step nothing changed, so it is an error.
        let e = walk(&card, &mut workflow(LINE), &ids(&["test"]), &request).await;
        assert_eq!(e.unwrap_err().code, ErrorCode::PermissionDenied);
    }

    #[tokio::test]
    async fn a_lost_answer_does_not_repeat_the_step() {
        let card = Fake {
            lose: "todo>doing",
            ..Fake::new("todo", workflow(LINE))
        };
        let walked = walk(
            &card,
            &mut workflow(LINE),
            &ids(&["review"]),
            &MoveRequest::default(),
        )
        .await
        .unwrap();
        assert_eq!(names(&walked.steps), ["doing", "review"]);
        assert!(walked.stop.is_none());
    }

    #[tokio::test]
    async fn asks_for_the_next_step_and_goes_on_from_there() {
        let card = Fake::new("todo", workflow(LINE));
        let mut map = Workflow::default();
        let targets = ids(&["review"]);
        let mut request = MoveRequest::default();
        let walked = walk(&card, &mut map, &targets, &request).await.unwrap();
        let Some(MoveStop::Choose { options }) = walked.stop else {
            panic!("{walked:?}");
        };
        assert_eq!(names(&options), ["doing"]);
        request.next_id = Some(options[0].id.clone());
        let walked = walk(&card, &mut map, &targets, &request).await.unwrap();
        assert_eq!(names(&walked.steps), ["doing", "review"]);
        assert!(map.knows("todo") && map.knows("doing"));
    }

    #[tokio::test]
    async fn stops_for_fields_and_for_conclusions() {
        let mut real = workflow(&[("done", &["test"])]);
        real.learn("todo", vec![with_field(step("todo", "done"))]);
        let card = Fake::new("todo", real.clone());
        let targets = ids(&["test"]);
        let mut request = MoveRequest::default();
        let walked = walk(&card, &mut real, &targets, &request).await.unwrap();
        assert!(matches!(walked.stop, Some(MoveStop::ConfirmDone { .. })));
        request.allow_done = true;
        let walked = walk(&card, &mut real, &targets, &request).await.unwrap();
        assert!(matches!(walked.stop, Some(MoveStop::Fields { .. })));
        assert_eq!(card.at(), "todo");
        let value = CardFieldValue::Option { id: "1".into() };
        request.fields.insert("resolution".into(), value);
        let walked = walk(&card, &mut real, &targets, &request).await.unwrap();
        assert_eq!(names(&walked.steps), ["done", "test"]);
    }

    #[tokio::test]
    async fn a_chosen_step_that_concludes_is_confirmed() {
        let real = workflow(&[("todo", &["done", "doing"])]);
        let card = Fake::new("todo", real);
        let mut map = Workflow::default();
        let targets = ids(&["review"]);
        let mut request = MoveRequest {
            next_id: Some("todo>done".into()),
            ..MoveRequest::default()
        };
        let walked = walk(&card, &mut map, &targets, &request).await.unwrap();
        assert!(matches!(walked.stop, Some(MoveStop::ConfirmDone { .. })));
        assert_eq!(card.at(), "todo");
        request.allow_done = true;
        let walked = walk(&card, &mut map, &targets, &request).await.unwrap();
        assert_eq!(names(&walked.steps), ["done"]);
        // When the conclusion is the target, there is nothing to confirm.
        let card = Fake::new("todo", workflow(&[("todo", &["done"])]));
        request.allow_done = false;
        let walked = walk(&card, &mut map, &ids(&["done"]), &request).await;
        assert!(walked.unwrap().stop.is_none());
    }

    #[tokio::test]
    async fn a_loop_ends() {
        let real = workflow(&[("a", &["b"]), ("b", &["a"])]);
        // The map promises a way out that the card does not have.
        let mut map = workflow(&[("b", &["c"])]);
        let card = Fake::new("a", real);
        let walked = walk(&card, &mut map, &ids(&["c"]), &MoveRequest::default())
            .await
            .unwrap();
        assert!(matches!(walked.stop, Some(MoveStop::Choose { .. })));
        assert_eq!(card.at(), "b");
    }
}
