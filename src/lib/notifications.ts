import { t } from "@/i18n";
import { notificationShow } from "@/ipc/commands";
import { usePrefs } from "@/stores/prefs";
import { useUi } from "@/stores/ui";
import { useVault } from "@/stores/vault";

/** Module that announces and knows how to open its items. */
export type NoticeOwner = "git" | "boards";
export interface Notice {
  /** What happened, already translated and without anything written by other people. */
  title: string;
  /** Project, key or number: enough to know which item it is. */
  subject: string;
  /** Title of the item. Only shown if the preference allows it. */
  detail?: string;
  /** Returned to `onNoticeOpen`. */
  item: string;
}

/** More than this at once becomes a single notice with the total. */
export const MAX_NOTICES = 3;

const openers = new Map<NoticeOwner, (item: string | null) => unknown>();
let waiting: { owner: NoticeOwner; item: string | null } | null = null;

/** `null`: the notice was about several items, so the module opens its page. */
export function onNoticeOpen(owner: NoticeOwner, open: (item: string | null) => unknown) {
  openers.set(owner, open);
}

/** `summary` is the title when there are too many, such as "12 news in Git". */
export async function announce(owner: NoticeOwner, notices: Notice[], summary: (count: number) => string) {
  if (!notices.length || !useVault().ready) return;
  const { systemNotifications, notificationTitles } = usePrefs().value;
  const list =
    notices.length > MAX_NOTICES
      ? [{ title: summary(notices.length), body: "", item: null }]
      : notices.map((n) => ({ title: n.title, body: notificationTitles && n.detail ? `${n.subject}: ${n.detail}` : n.subject, item: n.item }));
  // In front of the user, the notice of the system would only cover the app.
  const inside = document.hasFocus();
  for (const { title, body, item } of list) {
    if (inside) useUi().toast("info", title, body || undefined, undefined, { label: t("notices.open"), run: () => Promise.resolve(openers.get(owner)?.(item)) });
    else if (systemNotifications) await notificationShow({ title, body, target: JSON.stringify({ owner, item }) });
  }
}

/** The user clicked a notification of the system. With the vault locked, it waits for the unlock. */
export function noticeClicked(target: string) {
  try {
    const { owner, item } = JSON.parse(target) as { owner: NoticeOwner; item: string | null };
    waiting = { owner, item };
  } catch {
    return;
  }
  openWaiting();
}
export function openWaiting() {
  if (!waiting || !useVault().ready) return;
  const { owner, item } = waiting;
  waiting = null;
  Promise.resolve(openers.get(owner)?.(item)).catch(useUi().fail);
}
