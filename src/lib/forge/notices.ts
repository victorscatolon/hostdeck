/** What happened between two readings of the inbox, to tell the user. */
import { t } from "@/i18n";
import type { ForgeAccount } from "@/ipc/bindings/ForgeAccount";
import type { ForgeInbox } from "@/ipc/bindings/ForgeInbox";
import type { PullRef } from "@/ipc/bindings/PullRef";
import type { PullSummary } from "@/ipc/bindings/PullSummary";
import type { PullThread } from "@/ipc/bindings/PullThread";
import type { Notice } from "@/lib/notifications";
import { useTabs } from "@/stores/tabs";
import { openWeb } from "../observe/explore-query";
import { openIssue } from "./projects";
import { numberOf, openPull } from "./pulls";

type NewsKind = "review" | "pipelineFailed" | "pipelinePassed" | "comment" | "mention" | "issue";
export interface News {
  kind: NewsKind;
  target: "pull" | "issue" | "other";
  project: string;
  number: number | null;
  title: string;
  url: string;
}

/** After a long silence many pulls have changed: only these have their comments read. */
const MAX_READ = 10;
const keyOf = (r: PullRef) => `${r.project}\n${r.number}`;
const ofPull = (kind: NewsKind, p: PullSummary): News => ({ kind, target: "pull", ...p.reference, title: p.title, url: p.url });
const asked = (inbox: ForgeInbox) => inbox.items.filter((i) => i.group === "review" && i.pull.myReview === "pending").map((i) => i.pull);

export type Wanted = Pick<ForgeAccount, "notifyReviews" | "notifyPipelines" | "notifyComments">;
/** `threads` reads the conversations of a pull of the user that changed. */
export async function newsOf(before: ForgeInbox, after: ForgeInbox, wanted: Wanted, threads: (pull: PullRef) => Promise<PullThread[]>): Promise<News[]> {
  const news: News[] = [];
  if (wanted.notifyReviews) {
    const known = new Set(asked(before).map((p) => keyOf(p.reference)));
    news.push(...asked(after).filter((p) => !known.has(keyOf(p.reference))).map((p) => ofPull("review", p)));
  }
  const old = new Map(before.mine.map((p) => [keyOf(p.reference), p]));
  const mine = after.mine.flatMap((now) => {
    const was = old.get(keyOf(now.reference));
    return was ? [{ was, now }] : [];
  });
  if (wanted.notifyPipelines) {
    for (const { was, now } of mine) {
      if (now.pipeline !== "failed" && now.pipeline !== "success") continue;
      // A quick one starts and ends between two readings: then only the commit tells.
      if (was.pipeline !== now.pipeline || was.headSha !== now.headSha) news.push(ofPull(now.pipeline === "failed" ? "pipelineFailed" : "pipelinePassed", now));
    }
  }
  if (wanted.notifyComments) {
    const known = new Set(before.mentions.map((m) => m.id));
    // Without the previous ones, all of them would look new.
    const mentions = before.mentionsError ? [] : after.mentions.filter((m) => !known.has(m.id));
    news.push(...mentions.map((m): News => ({ kind: m.target === "issue" ? "issue" : "mention", target: m.target, project: m.project, number: m.number, title: m.title, url: m.url })));
    const mentioned = new Set(mentions.flatMap((m) => (m.target === "pull" && m.number !== null ? [keyOf({ project: m.project, number: m.number })] : [])));
    const changed = mine.filter(({ was, now }) => was.updatedAt !== now.updatedAt && !mentioned.has(keyOf(now.reference))).slice(0, MAX_READ);
    const found = await Promise.allSettled(changed.map(async ({ was, now }) => ({ was, now, all: await threads(now.reference) })));
    for (const one of found) {
      if (one.status !== "fulfilled") continue;
      const { was, now, all } = one.value;
      if (all.some((x) => x.comments.some((c) => !c.system && c.author.username !== after.me && c.createdAt > was.updatedAt))) news.push(ofPull("comment", now));
    }
  }
  return news;
}

export const noticeOf = (account: ForgeAccount, n: News): Notice => ({
  title: t(`forge.notice.${n.kind}`),
  subject: `${n.project}${n.number === null ? "" : n.target === "pull" ? numberOf(account.kind, n.number) : `#${n.number}`}`,
  detail: n.title,
  item: JSON.stringify({ accountId: account.id, ...n }),
});

/** `null` is about several: the page of the module has them. */
export function openNotice(item: string | null) {
  if (item === null) return useTabs().openSingleton("git");
  const { accountId, target, project, number, title, url } = JSON.parse(item) as News & { accountId: string };
  if (number === null || target === "other") return openWeb(url);
  (target === "pull" ? openPull : openIssue)(accountId, { project, number }, title);
}
