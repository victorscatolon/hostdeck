use crate::server::{Answer, Server};
use crate::*;
use std::sync::Mutex;

fn quiet(_: ApiRunEvent) {}

impl Deck {
    fn run_options(&self) -> ApiRunOptions {
        ApiRunOptions {
            collection_id: self.id.clone(),
            iterations: 1,
            ..ApiRunOptions::default()
        }
    }
    async fn run(&self, options: ApiRunOptions) -> (ApiRunSummary, Vec<String>) {
        let steps = Mutex::new(Vec::new());
        let event = |e: ApiRunEvent| {
            if let ApiRunEvent::Step { step } = e {
                steps
                    .lock()
                    .unwrap()
                    .push(format!("{}:{}", step.iteration, step.name));
            }
        };
        let summary = self
            .api
            .run(options, &event, &CancellationToken::new())
            .await
            .unwrap();
        (summary, steps.into_inner().unwrap())
    }
    async fn add_test(&self, name: &str, url: &str, test: &str) -> ApiRequest {
        let mut request = self.new_request(name, url);
        request.scripts.test = test.into();
        self.save(request).await
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn follows_the_tree_the_data_and_the_scripts() {
    let server = Server::echo().await;
    let d = deck().await;
    let url = server.at("/{{name}}/{{count}}");
    let folder = d.folder("F", None).await;
    let first = d
        .add_test(
            "first",
            &url,
            "pm.collectionVariables.set('count', Number(pm.variables.get('count') || 0) + 1);",
        )
        .await;
    let mut inside = d.new_request("inside", &url);
    inside.folder_id = Some(folder.id.clone());
    d.save(inside).await;
    d.add_test("jump", &url, "pm.test('t', () => pm.expect(pm.info.iteration).to.be.below(1)); pm.execution.setNextRequest('last');").await;
    d.add("never", &url).await;
    d.add("last", &url).await;
    let data = d.dir.path().join("data.csv");
    std::fs::write(&data, "name\nana\n\"b,c\"\n").unwrap();
    let options = ApiRunOptions {
        iterations: 0,
        data_path: Some(data.to_string_lossy().into_owned()),
        ..d.run_options()
    };
    let (summary, steps) = d.run(options.clone()).await;
    assert_eq!(
        steps,
        [
            "0:inside", "0:first", "0:jump", "0:last", "1:inside", "1:first", "1:jump", "1:last"
        ]
    );
    assert_eq!(
        (
            summary.iterations,
            summary.requests,
            summary.passed,
            summary.failed
        ),
        (2, 8, 1, 1)
    );
    assert!(!summary.cancelled && summary.average_ms > 0.0);
    let paths: Vec<_> = server.got().into_iter().map(|g| g.path).collect();
    assert_eq!(paths[3], "/ana/1");
    assert_eq!(paths[7], "/b,c/2");
    // The variables of a run are left behind unless asked for.
    assert!(d.api.local(&d.id).await.unwrap().values.is_empty());
    d.run(ApiRunOptions {
        keep_variables: true,
        ..options.clone()
    })
    .await;
    assert_eq!(
        d.api.local(&d.id).await.unwrap().values["collection"]["count"].value,
        "2"
    );

    let some = ApiRunOptions {
        items: vec![
            ApiRunItem {
                id: first.id,
                folder: false,
            },
            ApiRunItem {
                id: folder.id,
                folder: true,
            },
        ],
        ..d.run_options()
    };
    assert_eq!(d.run(some).await.1, ["0:inside", "0:first"]);
    let (summary, _) = d
        .run(ApiRunOptions {
            stop_on_failure: true,
            ..options
        })
        .await;
    assert_eq!(summary.requests, 7);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_circle_ends() {
    let server = Server::echo().await;
    let d = deck().await;
    // Without scripts in the way of the time: the answer decides nothing.
    d.add_test(
        "again",
        &server.at("/"),
        "pm.execution.setNextRequest('again');",
    )
    .await;
    let (summary, steps) = d.run(d.run_options()).await;
    assert_eq!(steps.len(), 1000);
    assert_eq!(summary.failed_requests, 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn reports_and_cancelling() {
    let server = Server::start(|_| Answer::json("{}")).await;
    let d = deck().await;
    d.add_test(
        "good",
        &server.at("/"),
        "pm.test('yes', () => {}); pm.test('no', () => pm.expect(1).to.equal(2));",
    )
    .await;
    d.add("broken", "http://127.0.0.1:1/").await;
    let (summary, _) = d.run(d.run_options()).await;
    assert_eq!(
        (summary.failed_requests, summary.passed, summary.failed),
        (1, 1, 1)
    );
    let path = d.dir.path().join("report.xml");
    d.api
        .run_report(&summary.id, &path, ApiReportFormat::Junit)
        .await
        .unwrap();
    let xml = std::fs::read_to_string(&path).unwrap();
    assert!(
        xml.contains(r#"tests="3" failures="1" errors="1""#),
        "{xml}"
    );
    d.api
        .run_report(&summary.id, &path, ApiReportFormat::Json)
        .await
        .unwrap();
    let json: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(json["requests"][0]["status"], 200);
    assert_eq!(
        code(d.api.run_report("nope", &path, ApiReportFormat::Json).await),
        ErrorCode::NotFound
    );

    // Locking stops it before the next request.
    let store = d.store.clone();
    let event = move |e: ApiRunEvent| {
        if matches!(e, ApiRunEvent::Step { .. }) {
            store.lock();
        }
    };
    let options = ApiRunOptions {
        iterations: 50,
        ..d.run_options()
    };
    let before = server.got().len();
    let summary = d
        .api
        .run(options.clone(), &event, &CancellationToken::new())
        .await
        .unwrap();
    assert!(summary.cancelled);
    assert_eq!(server.got().len(), before + 1);
    d.unlock().await;
    let cancel = CancellationToken::new();
    cancel.cancel();
    let summary = d.api.run(options, &quiet, &cancel).await.unwrap();
    assert!(summary.cancelled && summary.requests == 0);
}
