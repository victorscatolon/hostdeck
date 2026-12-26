import type { ForgeBranch } from "@/ipc/bindings/ForgeBranch";
import type { ForgePerson } from "@/ipc/bindings/ForgePerson";
import type { IssueRef } from "@/ipc/bindings/IssueRef";
import type { NamedItem } from "@/ipc/bindings/NamedItem";
import { forgeBranches, forgePeople, forgeProjects } from "@/ipc/commands";
import { useTabs } from "@/stores/tabs";

export const openIssue = (accountId: string, { project, number }: IssueRef, title = "") => useTabs().open({ kind: "issue", accountId, project, number, title });

export const personItem = (p: ForgePerson): NamedItem => ({ id: p.id, name: p.user.name || p.user.username });
const byName = (name: string): NamedItem => ({ id: name, name });
export const labelItem = (l: { name: string }) => byName(l.name);

/** What a `PickList` searches. */
export const searchPeople = (accountId: string, project: string) => async (text: string, opId: string) => (await forgePeople(accountId, project, text, true, opId)).map(personItem);
export const searchProjects = (accountId: string) => async (text: string, opId: string) => (await forgeProjects(accountId, text, true, opId)).map((p) => byName(p.path));
export const searchLabels = (labels: () => { name: string }[]) => (text: string) => Promise.resolve(labels().filter((l) => l.name.toLowerCase().includes(text.toLowerCase())).map(labelItem));
/** The own branches still without a pull come first: they are the likely ones. */
export const likelyFirst = (branches: ForgeBranch[]) => {
  const likely = (b: ForgeBranch) => b.mine && !b.hasPull;
  return [...branches.filter(likely), ...branches.filter((b) => !likely(b))];
};
export const searchBranches = (accountId: string, project: string, order = (b: ForgeBranch[]) => b) => async (text: string, opId: string) => order(await forgeBranches(accountId, project, text, true, opId)).map((b) => byName(b.name));

/** `feature/123-add-search` becomes "Add search". */
export function titleFrom(branch: string) {
  const words = (branch.split("/").at(-1) ?? "").replace(/[-_]+/g, " ").replace(/^\d+\s+/, "").trim();
  return words.charAt(0).toUpperCase() + words.slice(1);
}

/** What was added and removed between two choices. */
export function changeOf(before: NamedItem[], after: NamedItem[]) {
  const ids = (items: NamedItem[]) => items.map((i) => i.id);
  const [was, is] = [ids(before), ids(after)];
  return { add: is.filter((id) => !was.includes(id)), remove: was.filter((id) => !is.includes(id)) };
}
