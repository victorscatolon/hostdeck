//! Ready-made queries about the health of a database. Running them is up to the caller.
//!
//! Each one either sees everything or fails. The views of sessions hide what belongs to other users
//! without saying so, and the count would be wrong, so each query first asks for the privilege.
use portopus_core::model::DbDriver;
use portopus_core::observe::{CatalogItem, Signal};

pub struct HealthQuery {
    pub id: &'static str,
    /// Only reads. The first row and column is the value of a number widget.
    pub sql: &'static str,
}

const fn q(id: &'static str, sql: &'static str) -> HealthQuery {
    HealthQuery { id, sql }
}

/// `INNODB_TRX` refuses who lacks PROCESS, while `PROCESSLIST` would show only their own sessions.
/// It is read first because of the `STRAIGHT_JOIN`.
macro_rules! mysql_process {
    () => {
        "(SELECT COUNT(*) AS n FROM information_schema.INNODB_TRX) AS privilege STRAIGHT_JOIN "
    };
}

/// `information_schema` hides the tables without privileges. The sum overflows, and the message has
/// the name of the column, which the `LIMIT` keeps from being replaced by its expression, when the user
/// has no SELECT on the whole database. A SELECT that comes from a role is not seen here.
macro_rules! mysql_whole_database {
    () => {
        "(SELECT COUNT(*) = 0 AS needs_select_on_the_whole_database FROM (\
           SELECT 1 FROM information_schema.USER_PRIVILEGES WHERE PRIVILEGE_TYPE = 'SELECT' \
           UNION ALL \
           SELECT 1 FROM information_schema.SCHEMA_PRIVILEGES \
           WHERE PRIVILEGE_TYPE = 'SELECT' AND DATABASE() LIKE TABLE_SCHEMA) AS granted LIMIT 1) AS privilege"
    };
}

macro_rules! mysql_tables {
    () => {
        "(TABLE_SCHEMA = DATABASE() OR (DATABASE() IS NULL AND TABLE_SCHEMA NOT IN \
         ('mysql', 'sys', 'information_schema', 'performance_schema')))"
    };
}

/// Sessions of people and applications, without the ones of the server.
macro_rules! mysql_running {
    () => {
        "p.ID <> CONNECTION_ID() AND p.USER NOT IN ('system user', 'event_scheduler') \
         AND p.COMMAND NOT IN ('Sleep', 'Daemon', 'Binlog Dump', 'Binlog Dump GTID')"
    };
}

/// MySQL 5.7 or later and MariaDB, except the replication, which needs MySQL 8.0.22 or MariaDB 10.5.
const MYSQL: &[HealthQuery] = &[
    q(
        "connections",
        concat!(
            "SELECT COUNT(*) AS connections, MAX(@@max_connections) AS max_connections FROM ",
            mysql_process!(),
            "information_schema.PROCESSLIST AS p \
             WHERE p.USER NOT IN ('system user', 'event_scheduler')"
        ),
    ),
    q(
        "activeQueries",
        concat!(
            "SELECT COUNT(*) AS active_queries FROM ",
            mysql_process!(),
            "information_schema.PROCESSLIST AS p WHERE ",
            mysql_running!()
        ),
    ),
    q(
        "slowQueries",
        concat!(
            "SELECT p.TIME AS seconds, p.ID AS id, p.USER AS user, p.DB AS db, p.STATE AS state, \
             LEFT(p.INFO, 1000) AS query FROM ",
            mysql_process!(),
            "information_schema.PROCESSLIST AS p WHERE ",
            mysql_running!(),
            " AND p.TIME >= 5 ORDER BY p.TIME DESC"
        ),
    ),
    q(
        "locks",
        concat!(
            "SELECT COALESCE(TIMESTAMPDIFF(SECOND, t.trx_wait_started, NOW()), p.TIME) \
             AS waiting_seconds, p.ID AS id, p.USER AS user, p.DB AS db, \
             COALESCE(t.trx_state, p.STATE) AS state, LEFT(p.INFO, 1000) AS query FROM ",
            mysql_process!(),
            "information_schema.PROCESSLIST AS p \
             LEFT JOIN information_schema.INNODB_TRX AS t ON t.trx_mysql_thread_id = p.ID \
             WHERE t.trx_state = 'LOCK WAIT' OR p.STATE LIKE 'Waiting for%lock' \
             ORDER BY waiting_seconds DESC"
        ),
    ),
    q(
        "databaseSize",
        concat!(
            "SELECT s.bytes FROM ",
            mysql_whole_database!(),
            " STRAIGHT_JOIN (SELECT COALESCE(SUM(DATA_LENGTH + INDEX_LENGTH), 0) AS bytes \
             FROM information_schema.TABLES WHERE ",
            mysql_tables!(),
            ") AS s WHERE 18446744073709551615 + privilege.needs_select_on_the_whole_database > 0"
        ),
    ),
    q(
        "largestTables",
        concat!(
            "SELECT CONCAT(t.TABLE_SCHEMA, '.', t.TABLE_NAME) AS table_name, \
             t.DATA_LENGTH + t.INDEX_LENGTH AS bytes, t.INDEX_LENGTH AS index_bytes, \
             t.TABLE_ROWS AS estimated_rows FROM ",
            mysql_whole_database!(),
            " STRAIGHT_JOIN information_schema.TABLES AS t \
             WHERE 18446744073709551615 + privilege.needs_select_on_the_whole_database > 0 \
             AND t.TABLE_TYPE = 'BASE TABLE' AND ",
            mysql_tables!(),
            " ORDER BY bytes DESC LIMIT 20"
        ),
    ),
    // There is no other way that works on both servers: a table, empty when it is not a replica.
    q("replicationLag", "SHOW REPLICA STATUS"),
    q(
        "cacheHitRatio",
        "SELECT ROUND(100 * (1 - SUM(IF(NAME = 'buffer_pool_reads', COUNT, 0)) \
         / NULLIF(SUM(IF(NAME = 'buffer_pool_read_requests', COUNT, 0)), 0)), 2) AS percent \
         FROM information_schema.INNODB_METRICS \
         WHERE NAME IN ('buffer_pool_reads', 'buffer_pool_read_requests')",
    ),
];

/// `pg_stat_activity` empties what the user may not see. The text that is not a boolean becomes the
/// message of the error.
macro_rules! pg_sees_all {
    () => {
        "CASE WHEN pg_has_role(current_user, 'pg_read_all_stats', 'USAGE') THEN true \
         ELSE (current_user || ' needs the role pg_read_all_stats')::boolean END"
    };
}

/// PostgreSQL 10 or later.
const POSTGRES: &[HealthQuery] = &[
    q(
        "connections",
        "SELECT sum(numbackends)::bigint AS connections, \
         current_setting('max_connections')::int AS max_connections FROM pg_stat_database",
    ),
    q(
        "activeQueries",
        concat!(
            "SELECT count(*) AS active_queries FROM pg_stat_activity WHERE ",
            pg_sees_all!(),
            " AND state = 'active' AND backend_type = 'client backend' AND pid <> pg_backend_pid()"
        ),
    ),
    q(
        "slowQueries",
        concat!(
            "SELECT round(extract(epoch FROM clock_timestamp() - query_start)::numeric, 1) AS seconds, \
             pid, usename::text AS username, datname::text AS db, \
             concat_ws(': ', wait_event_type, wait_event) AS waiting_for, left(query, 1000) AS query \
             FROM pg_stat_activity WHERE ",
            pg_sees_all!(),
            " AND state = 'active' AND backend_type = 'client backend' AND pid <> pg_backend_pid() \
             AND query_start < clock_timestamp() - interval '5 seconds' ORDER BY query_start"
        ),
    ),
    q(
        "locks",
        concat!(
            "SELECT round(extract(epoch FROM clock_timestamp() - w.state_change)::numeric, 1) \
             AS waiting_seconds, w.pid AS waiting_pid, w.usename::text AS waiting_user, \
             left(w.query, 1000) AS waiting_query, b.pid AS blocking_pid, \
             b.usename::text AS blocking_user, b.state AS blocking_state, \
             left(b.query, 1000) AS blocking_query \
             FROM pg_stat_activity AS w \
             JOIN pg_stat_activity AS b ON b.pid = ANY(pg_blocking_pids(w.pid)) WHERE ",
            pg_sees_all!(),
            " AND w.wait_event_type = 'Lock' ORDER BY w.state_change"
        ),
    ),
    q(
        "databaseSize",
        "SELECT pg_database_size(current_database()) AS bytes",
    ),
    q(
        "largestTables",
        "SELECT n.nspname || '.' || c.relname AS table_name, \
         pg_total_relation_size(c.oid) AS bytes, pg_indexes_size(c.oid) AS index_bytes, \
         CASE WHEN c.reltuples < 0 THEN NULL ELSE c.reltuples::bigint END AS estimated_rows \
         FROM pg_class AS c JOIN pg_namespace AS n ON n.oid = c.relnamespace \
         WHERE c.relkind IN ('r', 'm') AND n.nspname NOT IN ('pg_catalog', 'information_schema') \
         ORDER BY pg_total_relation_size(c.oid) DESC LIMIT 20",
    ),
    // On a replica, how old the last change applied is, or 0 when it has applied all it received. On
    // a primary, the slowest replica; empty without replicas.
    q(
        "replicationLag",
        concat!(
            "SELECT CASE WHEN NOT pg_is_in_recovery() \
             THEN (SELECT round(max(extract(epoch FROM coalesce(replay_lag, interval '0')))::numeric, 3) \
             FROM pg_stat_replication) \
             WHEN pg_last_wal_receive_lsn() = pg_last_wal_replay_lsn() \
             AND EXISTS (SELECT 1 FROM pg_stat_wal_receiver) THEN 0 \
             ELSE round(extract(epoch FROM clock_timestamp() - pg_last_xact_replay_timestamp())::numeric, 3) \
             END AS seconds, pg_is_in_recovery() AS is_replica, \
             (SELECT count(*) FROM pg_stat_replication) AS replicas WHERE ",
            pg_sees_all!()
        ),
    ),
    q(
        "cacheHitRatio",
        "SELECT round(100.0 * blks_hit / nullif(blks_hit + blks_read, 0), 2) AS percent \
         FROM pg_stat_database WHERE datname = current_database()",
    ),
];

/// `dm_os_sys_info` refuses who lacks VIEW SERVER STATE; the views of sessions only hide rows.
const SQLSERVER: &[HealthQuery] = &[
    q(
        "connections",
        "SELECT COUNT(*) AS connections FROM sys.dm_exec_sessions AS s \
         CROSS JOIN sys.dm_os_sys_info AS i WHERE s.is_user_process = 1",
    ),
    q(
        "activeQueries",
        "SELECT COUNT(*) AS active_queries FROM sys.dm_exec_requests AS r \
         CROSS JOIN sys.dm_os_sys_info AS i \
         JOIN sys.dm_exec_sessions AS s ON s.session_id = r.session_id \
         WHERE s.is_user_process = 1 AND r.session_id <> @@SPID",
    ),
    q(
        "slowQueries",
        "SELECT r.total_elapsed_time / 1000 AS seconds, r.session_id, s.login_name, \
         DB_NAME(r.database_id) AS db, r.wait_type, LEFT(t.text, 1000) AS query \
         FROM sys.dm_exec_requests AS r CROSS JOIN sys.dm_os_sys_info AS i \
         JOIN sys.dm_exec_sessions AS s ON s.session_id = r.session_id \
         OUTER APPLY sys.dm_exec_sql_text(r.sql_handle) AS t \
         WHERE s.is_user_process = 1 AND r.session_id <> @@SPID AND r.total_elapsed_time >= 5000 \
         ORDER BY r.total_elapsed_time DESC",
    ),
    q(
        "locks",
        "SELECT r.wait_time / 1000 AS waiting_seconds, r.session_id AS waiting_session, \
         r.blocking_session_id AS blocking_session, r.wait_type, r.wait_resource, \
         LEFT(t.text, 1000) AS waiting_query \
         FROM sys.dm_exec_requests AS r CROSS JOIN sys.dm_os_sys_info AS i \
         OUTER APPLY sys.dm_exec_sql_text(r.sql_handle) AS t \
         WHERE r.blocking_session_id <> 0 ORDER BY r.wait_time DESC",
    ),
    q(
        "databaseSize",
        "SELECT SUM(CAST(size AS bigint)) * 8192 AS bytes FROM sys.database_files",
    ),
    // A table whose name the user may not see still counts.
    q(
        "largestTables",
        "SELECT TOP (20) COALESCE(OBJECT_SCHEMA_NAME(p.object_id) + '.' + OBJECT_NAME(p.object_id), \
         CONCAT('object ', p.object_id)) AS table_name, \
         SUM(p.reserved_page_count) * 8192 AS bytes, \
         SUM(CASE WHEN p.index_id IN (0, 1) THEN p.row_count ELSE 0 END) AS estimated_rows \
         FROM sys.dm_db_partition_stats AS p \
         WHERE COALESCE(OBJECTPROPERTY(p.object_id, 'IsMSShipped'), 0) = 0 \
         GROUP BY p.object_id ORDER BY bytes DESC",
    ),
    q(
        "cacheHitRatio",
        "SELECT CAST(100.0 * MAX(CASE WHEN counter_name = 'Buffer cache hit ratio' \
         THEN cntr_value END) / NULLIF(MAX(CASE WHEN counter_name = 'Buffer cache hit ratio base' \
         THEN cntr_value END), 0) AS decimal(5, 2)) AS percent_hit \
         FROM sys.dm_os_performance_counters WHERE object_name LIKE '%Buffer Manager%'",
    ),
];

/// `system.parts` and `system.tables` hide what the user may not see, so the size is the total of the
/// server and there is no list of tables.
const CLICKHOUSE: &[HealthQuery] = &[
    q(
        "connections",
        "SELECT sum(value) AS connections FROM system.metrics WHERE metric IN \
         ('TCPConnection', 'HTTPConnection', 'MySQLConnection', 'PostgreSQLConnection')",
    ),
    q(
        "activeQueries",
        "SELECT count() AS active_queries FROM system.processes WHERE query_id != queryID()",
    ),
    q(
        "slowQueries",
        "SELECT round(elapsed, 1) AS seconds, query_id, user, current_database AS db, \
         read_rows, memory_usage, substring(query, 1, 1000) AS query FROM system.processes \
         WHERE query_id != queryID() AND elapsed >= 5 ORDER BY elapsed DESC",
    ),
    q(
        "databaseSize",
        "SELECT toUInt64(value) AS bytes_of_all_databases FROM system.asynchronous_metrics \
         WHERE metric = 'TotalBytesOfMergeTreeTables'",
    ),
    q(
        "cacheHitRatio",
        "SELECT round(100 * sumIf(value, event = 'MarkCacheHits') / nullIf(sum(value), 0), 2) \
         AS percent FROM system.events WHERE event IN ('MarkCacheHits', 'MarkCacheMisses')",
    ),
];

const SQLITE: &[HealthQuery] = &[q(
    "databaseSize",
    "SELECT c.page_count * s.page_size AS bytes \
     FROM pragma_page_count() AS c, pragma_page_size() AS s",
)];

pub fn health_queries(driver: DbDriver) -> &'static [HealthQuery] {
    match driver {
        DbDriver::Mysql => MYSQL,
        DbDriver::Postgres => POSTGRES,
        DbDriver::Sqlserver => SQLSERVER,
        DbDriver::Clickhouse => CLICKHOUSE,
        DbDriver::Sqlite => SQLITE,
        DbDriver::Oracle | DbDriver::Mongodb | DbDriver::Redis => &[],
    }
}

pub fn presets(driver: DbDriver) -> Vec<CatalogItem> {
    health_queries(driver)
        .iter()
        .map(|q| CatalogItem {
            id: q.id.to_owned(),
            signal: Some(Signal::Metrics),
            ..CatalogItem::default()
        })
        .collect()
}
