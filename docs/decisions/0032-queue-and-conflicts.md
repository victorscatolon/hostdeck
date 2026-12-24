# 0032: Queue, parallelism and conflicts

**Decision.**
- The configurable parallelism counts tasks. Within a folder, up to 32 files are open (2 if large), sharing the same
  memory window, to make up for latency.
- Conflicts are asked about right after the survey, before copying. "Apply to all" holds for the task and for the others
  of the same `enqueue` call.
- A file with an error does not interrupt the folder: the task ends in `Failed` with the summary, and `retry` repeats only
  what was missing. A connection drop has automatic retries.
- Links to files are copied as files. Links to folders and special files are not copied: the task ends in `Done` with a
  warning in `error` (`Unsupported`).
- Subscribers pull the changes by revision number, at most every 200 ms. A slow subscriber receives only the latest
  state, without piling up a queue.
