# 0110: Containers through the API of Docker

**Context.** Docker and Podman may be on this computer, in WSL or on a host. Reading the text of `docker ps` needs a new process
for each question (about 440 ms through WSL), says nothing when something changes, and differs between the two engines.

**Decision.** `crates/containers` speaks the HTTP API of Docker, which Podman also offers. Only the way in changes: a socket or a
named pipe on this computer, and `docker system dial-stdio` (or `podman system dial-stdio`) through `wsl.exe` or an SSH channel
elsewhere. That is the way the Docker client itself reaches a host. The API is never exposed on a port. A complete client such as
`bollard` was left out: little of the API is used, and the connection had to be ours anyway.

The list follows the events of the engine, so nothing is polled except CPU and memory. The terminal inside a container is the
exception: it runs the `exec -it` of the command line in the terminal that already exists.

**Consequences.** WSL and hosts need the command line of the engine installed, and so does the terminal on this computer. Podman
needs its API socket active; the page says how, but never changes the system.
