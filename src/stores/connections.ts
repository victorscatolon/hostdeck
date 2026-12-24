import { defineStore } from "pinia";
import { ref, shallowReactive } from "vue";
import type { AuthPrompt } from "@/ipc/bindings/AuthPrompt";
import type { ConnectionInfo } from "@/ipc/bindings/ConnectionInfo";
import type { HostKeyInfo } from "@/ipc/bindings/HostKeyInfo";
import * as ipc from "@/ipc/commands";

export type SshQuestion =
  | { type: "hostKey"; requestId: string; info: HostKeyInfo }
  | { type: "auth"; requestId: string; prompt: AuthPrompt };

export const useConnections = defineStore("connections", () => {
  const byHost = shallowReactive(new Map<string, ConnectionInfo>());
  /** Perguntas em fila: vários hosts podem conectar ao mesmo tempo (snippets, workspaces). */
  const questions = ref<SshQuestion[]>([]);

  const update = (info: ConnectionInfo) => byHost.set(info.hostId, info);
  async function load() {
    byHost.clear();
    for (const info of await ipc.sshConnections()) update(info);
  }
  const stateOf = (hostId: string) => byHost.get(hostId)?.state.state ?? "disconnected";

  const ask = (q: SshQuestion) => questions.value.push(q);
  const done = (requestId: string) => {
    questions.value = questions.value.filter((q) => q.requestId !== requestId);
  };
  async function answerKey(requestId: string, accept: boolean) {
    done(requestId);
    await ipc.sshAnswerHostKey(requestId, accept);
  }
  async function answerPrompt(requestId: string, answers: string[] | null) {
    done(requestId);
    await ipc.sshAnswerPrompt(requestId, answers);
  }
  return { byHost, questions, update, load, stateOf, ask, answerKey, answerPrompt };
});
