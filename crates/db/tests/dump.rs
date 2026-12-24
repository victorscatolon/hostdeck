#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod common;
use common::ssh::{self, Ssh};
use common::*;
use hostdeck_core::db::*;
use hostdeck_core::model::{DbDriver, TlsMode};
use hostdeck_core::{Error, ErrorCode, Secret};
use hostdeck_db::{DbSession, RemoteTools, dump, open, restore};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

/// Um por vez: `nothing_left` olha a pasta temporária do servidor, que é comum a todos.
static ONE_AT_A_TIME: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

fn tools(ssh: &Arc<Ssh>, driver: DbDriver) -> RemoteTools {
    let (address, port) = if driver == DbDriver::Mysql {
        ("mysql", 3306)
    } else {
        ("postgres", 5432)
    };
    RemoteTools {
        ssh: ssh.clone(),
        address: address.into(),
        port,
    }
}

async fn save(
    t: &DbTarget,
    r: Option<&RemoteTools>,
    path: &Path,
) -> Result<Vec<JobProgress>, Error> {
    let (tx, all) = progress();
    dump(t, r, path, tx, CancellationToken::new()).await?;
    Ok(all.await.unwrap())
}

async fn load(
    t: &DbTarget,
    r: Option<&RemoteTools>,
    path: &Path,
) -> Result<Vec<JobProgress>, Error> {
    let (tx, all) = progress();
    restore(t, r, path, tx, CancellationToken::new()).await?;
    Ok(all.await.unwrap())
}

/// Nada pode ficar no servidor: nem processos nem arquivos com a senha.
async fn nothing_left(ssh: &Arc<Ssh>) {
    eventually("limpeza no servidor", || async {
        ssh.output("ls -d /tmp/hostdeck.* 2>/dev/null; true")
            .await
            .is_empty()
    })
    .await;
}

async fn fill(s: &Arc<dyn DbSession>, driver: DbDriver) {
    if driver == DbDriver::Mysql {
        ok(s, r#"CREATE TABLE t (id INT PRIMARY KEY AUTO_INCREMENT, big BIGINT UNSIGNED, v TEXT, b BLOB); INSERT INTO t VALUES (1, 18446744073709551615, 'é; \'x\' \\ "🦀"', X'00FF27')"#).await;
        ok(s, "CREATE TRIGGER tr BEFORE INSERT ON t FOR EACH ROW BEGIN SET NEW.v = CONCAT(NEW.v, ';'); END; CREATE PROCEDURE p() BEGIN SELECT 1; END; CREATE VIEW vw AS SELECT id FROM t").await;
        ok(
            s,
            "INSERT INTO t (v, b) SELECT REPEAT('abc', 2000), REPEAT('\\0x', 100) FROM t",
        )
        .await;
        for _ in 0..9 {
            ok(s, "INSERT INTO t (big, v, b) SELECT id, v, b FROM t").await;
        }
    } else {
        ok(s, r"CREATE TABLE t (id serial PRIMARY KEY, big numeric, v text, b bytea); INSERT INTO t (big, v, b) VALUES ('NaN', E'é; \'x\' \\ \t🦀', '\x00ff27');
            CREATE FUNCTION p() RETURNS int AS $$ BEGIN RETURN 1; END; $$ LANGUAGE plpgsql; CREATE VIEW vw AS SELECT id FROM t").await;
        ok(s, "INSERT INTO t (big, v) SELECT n, repeat(md5(n::text), 100) FROM generate_series(1, 1000) n").await;
    }
}

async fn fingerprint(s: &Arc<dyn DbSession>, driver: DbDriver) -> Vec<Row> {
    last(
        s,
        if driver == DbDriver::Mysql {
            "SELECT id, big, MD5(v), MD5(b) FROM t ORDER BY id"
        } else {
            "SELECT id, big, md5(v), b FROM t ORDER BY id"
        },
    )
    .await
    .rows
}

async fn round_trip(driver: DbDriver) {
    with_database(driver, move |t| async move {
        let ssh = ssh::connect().await;
        let remote = tools(&ssh, driver);
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("d.sql");
        let s = open(t.clone()).await.unwrap();
        fill(&s, driver).await;
        let before = fingerprint(&s, driver).await;
        let all = save(&t, Some(&remote), &file).await.unwrap();
        assert_eq!(all.last().unwrap().done, std::fs::metadata(&file).unwrap().len());
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(!text.contains("hostdeck-test") && text.contains("vw"));

        ok(&s, "UPDATE t SET v = 'mudou' WHERE id < 100; INSERT INTO t (v) VALUES ('extra')").await;
        let all = load(&t, Some(&remote), &file).await.unwrap_or_else(|e| panic!("{e:?}"));
        let end = all.last().unwrap();
        assert_eq!((Some(end.done), end.total), (end.total, Some(text.len() as u64)));
        assert_eq!(fingerprint(&s, driver).await, before);
        ok(&s, if driver == DbDriver::Mysql { "CALL p()" } else { "SELECT p()" }).await;

        // Erro no meio do arquivo: mensagem da ferramenta, com a linha.
        let bad = dir.path().join("ruim.sql");
        std::fs::write(&bad, "INSERT INTO t (v) VALUES ('antes');\nINSERT INTO nada VALUES (1);\nINSERT INTO t (v) VALUES ('depois');\n").unwrap();
        let e = load(&t, Some(&remote), &bad).await.unwrap_err();
        assert!(e.code == ErrorCode::Database && e.message.contains("nada"), "{e:?}");
        let rows = one(&s, "SELECT count(*) FROM t WHERE v LIKE 'depois%'").await;
        assert_eq!(rows, "0");

        // Senha errada: erro de autenticação e o arquivo existente intacto.
        let wrong = DbTarget { password: Some(Secret::new("errada'\"\\ $x")), ..t.clone() };
        let e = save(&wrong, Some(&remote), &file).await.unwrap_err();
        assert_eq!(e.code, ErrorCode::AuthFailed, "{e:?}");
        assert!(!e.message.contains("errada'"));
        assert_eq!(std::fs::read_to_string(&file).unwrap(), text);
        nothing_left(&ssh).await;
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 2);
    }).await;
}

#[tokio::test]
#[ignore = "requer docker/compose.yml"]
async fn mysql_over_ssh() {
    let _turn = ONE_AT_A_TIME.lock().await;
    round_trip(DbDriver::Mysql).await;
}

#[tokio::test]
#[ignore = "requer docker/compose.yml"]
async fn postgres_over_ssh() {
    let _turn = ONE_AT_A_TIME.lock().await;
    round_trip(DbDriver::Postgres).await;
}

#[tokio::test]
#[ignore = "requer docker/compose.yml"]
async fn passwords_with_quotes_stay_hidden() {
    let _turn = ONE_AT_A_TIME.lock().await;
    let password = r#"a'b"c\d $(id) `x` #; é%"#;
    for driver in [DbDriver::Mysql, DbDriver::Postgres] {
        with_database(driver, move |t| async move {
            let ssh = ssh::connect().await;
            let user = unique("u")[..30].to_owned();
            let db = t.database.clone().unwrap();
            let admin = open(t.clone()).await.unwrap();
            let q = password.replace('\'', "''");
            let (create, drop) = if driver == DbDriver::Mysql {
                (format!("CREATE USER '{user}'@'%' IDENTIFIED BY '{}'; GRANT ALL ON {db}.* TO '{user}'@'%'", q.replace('\\', "\\\\")), format!("DROP USER '{user}'@'%'"))
            } else {
                (format!("CREATE USER {user} PASSWORD '{q}'; ALTER DATABASE {db} OWNER TO {user}"), format!("REASSIGN OWNED BY {user} TO deck; DROP USER {user}"))
            };
            ok(&admin, &create).await;
            let t = DbTarget { username: user.clone(), password: Some(Secret::new(password)), ..t };
            let work = {
                let (t, ssh) = (t.clone(), ssh.clone());
                tokio::spawn(async move {
                    let s = open(t.clone()).await.unwrap();
                    ok(&s, if driver == DbDriver::Mysql { "CREATE TABLE t (id INT PRIMARY KEY)" } else { "CREATE SCHEMA a; CREATE TABLE a.t (id int)" }).await;
                    s.close().await;
                    let dir = tempfile::tempdir().unwrap();
                    let file = dir.path().join("d.sql");
                    save(&t, Some(&tools(&ssh, driver)), &file).await.unwrap_or_else(|e| panic!("{e:?}"));
                    // Enquanto uma restauração espera por dados, os processos do servidor não mostram a senha.
                    let mut big = std::fs::read(&file).unwrap();
                    let sleep = if driver == DbDriver::Mysql { "SELECT SLEEP(3);\n" } else { "SELECT pg_sleep(3);\n" };
                    big.extend_from_slice(sleep.as_bytes());
                    std::fs::write(&file, big).unwrap();
                    let running = {
                        let (t, remote, file) = (t.clone(), tools(&ssh, driver), file.clone());
                        tokio::spawn(async move { load(&t, Some(&remote), &file).await })
                    };
                    tokio::time::sleep(Duration::from_millis(1500)).await;
                    let processes = ssh.output("ps -o args; cat /proc/[0-9]*/cmdline 2>/dev/null | tr '\\0' ' '").await;
                    let files = ssh.output("ls -ln /tmp/hostdeck.*/ 2>/dev/null").await;
                    running.await.unwrap().unwrap_or_else(|e| panic!("{e:?}"));
                    assert!(processes.contains(if driver == DbDriver::Mysql { "--defaults-file" } else { "psql" }), "{processes}");
                    assert!(!processes.contains("$(id)"), "{processes}");
                    assert!(files.lines().filter(|l| l.contains("options") || l.contains("ca")).all(|l| l.starts_with("-rw-------")), "{files}");
                    nothing_left(&ssh).await;
                })
            };
            let outcome = work.await;
            confirmed(&admin, &drop, &[&user]).await.unwrap();
            if let Err(e) = outcome {
                std::panic::resume_unwind(e.into_panic());
            }
        }).await;
    }
}

#[tokio::test]
#[ignore = "requer docker/compose.yml"]
async fn interruptions_leave_nothing_behind() {
    let _turn = ONE_AT_A_TIME.lock().await;
    for driver in [DbDriver::Mysql, DbDriver::Postgres] {
        with_database(driver, move |t| async move {
            let dir = tempfile::tempdir().unwrap();
            let file = dir.path().join("r.sql");
            let s = open(t.clone()).await.unwrap();
            ok(
                &s,
                "CREATE TABLE t (id INT PRIMARY KEY); INSERT INTO t VALUES (1), (2)",
            )
            .await;
            let wait = if driver == DbDriver::Mysql {
                "SELECT SLEEP(4);"
            } else {
                "SELECT pg_sleep(4);"
            };
            // Queda da conexão com a instrução ainda incompleta no cliente: o pedaço não pode rodar.
            std::fs::write(
                &file,
                format!(
                    "{wait}\nDELETE FROM t\n{}WHERE id = 3;\n",
                    "-- comentário\n".repeat(500_000)
                ),
            )
            .unwrap();
            for cancel_it in [true, false] {
                let ssh = ssh::connect().await;
                let cancel = CancellationToken::new();
                let (tx, _all) = progress();
                let work = {
                    let (t, remote, file, cancel) =
                        (t.clone(), tools(&ssh, driver), file.clone(), cancel.clone());
                    tokio::spawn(async move { restore(&t, Some(&remote), &file, tx, cancel).await })
                };
                tokio::time::sleep(Duration::from_millis(1500)).await;
                if cancel_it {
                    cancel.cancel()
                } else {
                    ssh.disconnect().await
                }
                let e = work.await.unwrap().unwrap_err();
                if cancel_it {
                    assert_eq!(e.code, ErrorCode::Cancelled, "{e:?}");
                }
                drop(ssh);
                let ssh = ssh::connect().await;
                nothing_left(&ssh).await;
                eventually("cliente encerrado", || async {
                    !ssh.output("ps -o args | grep -E '^(mysql|mariadb|psql) ' ; true")
                        .await
                        .contains(t.database.as_deref().unwrap())
                })
                .await;
                tokio::time::sleep(Duration::from_secs(4)).await;
                assert_eq!(
                    one(&s, "SELECT count(*) FROM t").await,
                    "2",
                    "{driver:?} {cancel_it}"
                );
            }
            // Dump cancelado não deixa arquivo.
            let cancel = CancellationToken::new();
            cancel.cancel();
            let ssh = ssh::connect().await;
            let out = dir.path().join("d.sql");
            let (tx, _all) = progress();
            assert_eq!(
                code(dump(&t, Some(&tools(&ssh, driver)), &out, tx, cancel).await),
                ErrorCode::Cancelled
            );
            assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
        })
        .await;
    }
}

#[tokio::test]
#[ignore = "requer docker/compose.yml"]
async fn strict_tls_is_kept_on_the_server() {
    let _turn = ONE_AT_A_TIME.lock().await;
    let ssh = ssh::connect().await;
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("d.sql");
    // O certificado do MySQL é autoassinado e o Postgres do compose não tem TLS.
    let my = DbTarget {
        tls: TlsMode::VerifyFull,
        ..target(DbDriver::Mysql)
    };
    let e = save(&my, Some(&tools(&ssh, DbDriver::Mysql)), &file)
        .await
        .unwrap_err();
    assert!(e.message.to_lowercase().contains("certificate"), "{e:?}");
    let pg = DbTarget {
        tls: TlsMode::Required,
        ..target(DbDriver::Postgres)
    };
    let e = save(&pg, Some(&tools(&ssh, DbDriver::Postgres)), &file)
        .await
        .unwrap_err();
    assert!(e.message.contains("SSL"), "{e:?}");
    let ro = DbTarget {
        read_only: true,
        ..target(DbDriver::Postgres)
    };
    std::fs::write(&file, "SELECT 1;").unwrap();
    assert_eq!(
        code(load(&ro, Some(&tools(&ssh, DbDriver::Postgres)), &file).await),
        ErrorCode::ReadOnly
    );
    let Ok(ca) = std::env::var("HOSTDECK_TEST_PG_TLS_CA") else {
        return;
    };
    let at = |name: &str| RemoteTools {
        ssh: ssh.clone(),
        address: name.into(),
        port: 5432,
    };
    let t = |ca: Option<&str>| DbTarget {
        tls: TlsMode::VerifyFull,
        ca_cert_path: ca.map(str::to_owned),
        ..target(DbDriver::Postgres)
    };
    save(&t(Some(&ca)), Some(&at("db.internal.test")), &file)
        .await
        .unwrap_or_else(|e| panic!("{e:?}"));
    assert!(
        save(&t(Some(&ca)), Some(&at("hostdeck-db-pgtls")), &file)
            .await
            .is_err()
    );
    assert!(
        save(&t(None), Some(&at("db.internal.test")), &file)
            .await
            .is_err()
    );
}

#[tokio::test]
#[ignore = "requer docker/compose.yml"]
async fn local_tools() {
    let _turn = ONE_AT_A_TIME.lock().await;
    for driver in [DbDriver::Mysql, DbDriver::Postgres] {
        with_database(driver, move |t| async move {
            let s = open(t.clone()).await.unwrap();
            fill(&s, driver).await;
            let before = fingerprint(&s, driver).await;
            let dir = tempfile::tempdir().unwrap();
            let file = dir.path().join("d.sql");
            match save(&t, None, &file).await {
                Ok(_) => {
                    load(&t, None, &file)
                        .await
                        .unwrap_or_else(|e| panic!("{e:?}"));
                    assert_eq!(fingerprint(&s, driver).await, before);
                    eprintln!("ida e volta com a ferramenta local: {driver:?}");
                    // Cancelar no meio de uma instrução não pode executar o pedaço já enviado.
                    let wait = if driver == DbDriver::Mysql {
                        "SELECT SLEEP(3);"
                    } else {
                        "SELECT pg_sleep(3);"
                    };
                    std::fs::write(
                        &file,
                        format!(
                            "{wait}\nDELETE FROM t\n{}WHERE id = 3;\n",
                            "-- comentário\n".repeat(500_000)
                        ),
                    )
                    .unwrap();
                    let cancel = CancellationToken::new();
                    let stop = cancel.clone();
                    tokio::spawn(async move {
                        tokio::time::sleep(Duration::from_millis(1000)).await;
                        stop.cancel();
                    });
                    let (tx, _all) = progress();
                    assert_eq!(
                        code(restore(&t, None, &file, tx, cancel).await),
                        ErrorCode::Cancelled
                    );
                    tokio::time::sleep(Duration::from_secs(4)).await;
                    assert_eq!(fingerprint(&s, driver).await, before);
                    let wrong = DbTarget {
                        password: Some(Secret::new("errada")),
                        ..t.clone()
                    };
                    assert_eq!(code(save(&wrong, None, &file).await), ErrorCode::AuthFailed);
                }
                Err(e) => {
                    assert_eq!(e.code, ErrorCode::NotFound, "{e:?}");
                    assert!(e.message.contains("not found on this computer"), "{e:?}");
                    eprintln!("ferramentas locais ausentes: {}", e.message);
                    assert!(!file.exists());
                }
            }
        })
        .await;
    }
}
