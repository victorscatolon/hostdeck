<script setup lang="ts">
import { CircleCheck, CircleDot, MessageSquare } from "@lucide/vue";
import { computed } from "vue";
import { useI18n } from "vue-i18n";
import UiEmpty from "@/components/ui/UiEmpty.vue";
import UiSpinner from "@/components/ui/UiSpinner.vue";
import ViewSection from "@/components/ViewSection.vue";
import type { ForgeAccount } from "@/ipc/bindings/ForgeAccount";
import type { ForgeMention } from "@/ipc/bindings/ForgeMention";
import { expiryState } from "@/lib/accounts/expiry";
import { openIssue } from "@/lib/forge/projects";
import { groupInboxes, numberOf, openPull } from "@/lib/forge/pulls";
import { openWeb } from "@/lib/observe/explore-query";
import { timeAgo } from "@/lib/observe/explore-rows";
import { useForge } from "@/stores/forge";
import AccountState from "./AccountState.vue";
import PullRow from "./PullRow.vue";
import TokenRenew from "./TokenRenew.vue";

const props = defineProps<{ accounts: ForgeAccount[] }>();
const { t } = useI18n();
const forge = useForge();
const byId = computed(() => new Map(props.accounts.map((a) => [a.id, a])));
const inboxes = computed(() => new Map([...forge.inboxes].filter(([id]) => byId.value.has(id))));
const groups = computed(() => groupInboxes(inboxes.value));
const mentions = computed(() => [...inboxes.value].flatMap(([id, inbox]) => inbox.mentions.map((m) => ({ account: byId.value.get(id)!, m }))).sort((a, b) => b.m.createdAt - a.m.createdAt));
const troubled = computed(() => props.accounts.flatMap((account) => { const error = forge.errorOf(account.id); return error ? [{ account, error }] : []; }));
/** Only the mentions failed: the rest of the inbox is complete. */
const partial = computed(() => props.accounts.filter((a) => inboxes.value.get(a.id)?.mentionsError));
const expiring = computed(() => props.accounts.filter((a) => expiryState(a.tokenExpiresOn) === "soon"));
const waiting = computed(() => props.accounts.some((a) => !inboxes.value.has(a.id) && !forge.errorOf(a.id)));
function openMention(account: ForgeAccount, m: ForgeMention) {
  if (m.number === null || m.target === "other") return openWeb(m.url);
  const open = m.target === "pull" ? openPull : openIssue;
  open(account.id, { project: m.project, number: m.number }, m.title);
}
</script>
<template>
  <AccountState v-for="x in troubled" :key="x.account.id" :account="x.account" :error="x.error" :at="forge.loadedAt(x.account.id)" :busy="forge.busy" @retry="forge.ask(x.account.id, false)" />
  <p v-for="a in partial" :key="a.id" role="status" class="mb-3 rounded-md bg-panel px-3 py-2 text-muted">{{ t("forge.inbox.noMentions", { name: a.name }) }}</p>
  <p v-for="a in expiring" :key="a.id" role="status" class="mb-3 flex flex-wrap items-center gap-x-2 rounded-md bg-panel px-3 py-2"><span class="font-semibold">{{ t("forge.renew.of", { name: a.name }) }}</span><TokenRenew :account="a" /></p>
  <ViewSection v-for="g in groups" :key="g.group" :title="t(`forge.group.${g.group}`)" :body="t(`forge.group.${g.group}Body`)">
    <ul class="border-t border-line"><PullRow v-for="i in g.items" :key="`${i.accountId} ${i.pull.reference.project} ${i.pull.reference.number}`" :pull="i.pull" :account="byId.get(i.accountId)!" :named="accounts.length > 1" /></ul>
  </ViewSection>
  <ViewSection v-if="mentions.length" :title="t('forge.group.mentions')" :body="t('forge.group.mentionsBody')">
    <ul class="border-t border-line">
      <li v-for="{ account, m } in mentions" :key="`${account.id} ${m.id}`" class="border-b border-line">
        <button type="button" class="flex w-full items-start gap-3 rounded-sm px-1.5 py-2 text-left hover:bg-hover focus-visible:-outline-offset-2" @click="openMention(account, m)">
          <component :is="m.target === 'issue' ? CircleDot : MessageSquare" :size="14" class="mt-0.5 shrink-0 text-muted" aria-hidden="true" />
          <span class="min-w-0 flex-1"><span class="block truncate font-semibold">{{ m.title }}</span><span class="block truncate text-xs text-muted"><template v-if="accounts.length > 1">{{ account.name }} · </template><span class="font-mono">{{ m.project }}{{ m.number === null ? "" : m.target === "pull" ? numberOf(account.kind, m.number) : `#${m.number}` }}</span> · {{ m.author.name || m.author.username }}</span></span>
          <span class="w-20 shrink-0 text-right text-xs text-muted">{{ timeAgo(m.createdAt) }}</span>
        </button>
      </li>
    </ul>
  </ViewSection>
  <p v-if="waiting" role="status" class="flex items-center gap-2 py-6 text-muted"><UiSpinner />{{ t("common.loading") }}</p>
  <UiEmpty v-else-if="!groups.length && !mentions.length && !troubled.length" :icon="CircleCheck" :title="t('forge.inbox.clear')" :body="t('forge.inbox.clearBody')" />
</template>
