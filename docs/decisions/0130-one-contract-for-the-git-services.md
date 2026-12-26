# 0130: One contract for the git services

**Context.** The Git panel puts GitLab, GitHub and Gitea on the same screen. They have the same ideas under other names, answer in
different shapes, and a self-hosted server may be years behind.

**Decision.** Each service is a module in `crates/forge/src/services` that implements `Forge`, as in
[ADR 0100](0100-one-contract-for-every-source.md). "Pull" is the word in the code for a pull request or a merge request; the
interface uses the one of the service. What asks for attention is decided once, in `attention.rs`, and not by the notifications of
each service, which differ and which GitHub only gives to classic tokens.

A pipeline carries its own project, because with a fork it runs there. Lists of GitLab come from GraphQL, which brings pipeline
and reviews in one request; the rest is REST. When the server does not know a field, the query is repeated without the newer ones,
and that is remembered. `health` separates a server that does not answer, which is normal with a VPN off, from a refused token.

**Consequences.** What only one service has does not appear. An old GitLab does not tell when a review was made, so new commits do
not bring the request back there. The list of everything the token can see comes without the state of the pipeline.
