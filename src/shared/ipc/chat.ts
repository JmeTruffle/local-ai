/**
 * Chat and history DTOs, validators and commands (stage 3). Shapes are pinned by
 * `contract.fixture.json`, which the Rust tests check as well. The WebView never
 * sees the server's port, URL or key: every request goes through Rust.
 */
import { Channel, invoke } from "@tauri-apps/api/core";

import {
  type IpcError,
  type IpcResult,
  isReasoningMode,
  parseSettings,
  type ReasoningMode,
  type Settings,
  toIpcError,
} from "./dto";

export type Role = "user" | "assistant";
export const MESSAGE_STATUSES = ["complete", "streaming", "cancelled", "error", "interrupted"] as const;
export type MessageStatus = (typeof MESSAGE_STATUSES)[number];

export type ConversationSummary = {
  id: number;
  title: string;
  titleIsAuto: boolean;
  /** Chosen in this chat; `null`: the default from settings. */
  reasoningMode: ReasoningMode | null;
  createdAt: string;
  updatedAt: string;
};

export type Usage = { promptTokens: number; completionTokens: number; cachedTokens: number | null };

export type Message = {
  id: number;
  conversationId: number;
  parentId: number | null;
  role: Role;
  content: string;
  reasoning: string | null;
  status: MessageStatus;
  finishReason: string | null;
  errorCode: string | null;
  modelLabel: string | null;
  usage: Usage | null;
  ctxSize: number | null;
  decodeTps: number | null;
  reasoningMs: number | null;
  /** From sending to the first delta (reasoning or answer). */
  ttftMs: number | null;
  /** From sending to the first answer delta. */
  answerMs: number | null;
  promptTps: number | null;
  promptMs: number | null;
  /** Prompt tokens processed for this reply (the rest came from the server's cache). */
  promptN: number | null;
  draftN: number | null;
  draftAccepted: number | null;
  /** Mode the reply was generated with; `null` if none was sent. */
  reasoningMode: ReasoningMode | null;
  /** Reasoning limit sent with the request, tokens. */
  reasoningBudget: number | null;
  createdAt: string;
  /** 1-based position among the versions of this message. */
  version: number;
  versionCount: number;
  prevVersionId: number | null;
  nextVersionId: number | null;
  /** Sent to the model as history (failed or empty replies are not). */
  inContext: boolean;
};

export type ListCursor = { updatedAt: string; id: number };
export type ConversationPage = { items: ConversationSummary[]; nextCursor: ListCursor | null };
export type SearchHit = {
  conversationId: number;
  title: string;
  /** `null` when the title matched. */
  messageId: number | null;
  snippet: string | null;
  updatedAt: string;
};
export type BranchPage = { messages: Message[]; hasEarlier: boolean };
export type Opened = BranchPage & { conversation: ConversationSummary; focusMessageId: number | null };
export type Begun = {
  conversation: ConversationSummary;
  /** `null` for a regenerated reply. */
  userMessage: Message | null;
  assistantMessage: Message;
};
export type Started = Begun & { requestId: number };
export type ActiveGeneration = {
  requestId: number;
  conversationId: number | null;
  assistantMessageId: number | null;
};
/**
 * `prompt`: exact tokens of the request that sending now would make (the
 * branch as sent to the model plus the draft), counted by the server.
 */
export type ContextInfo = {
  limit: number | null;
  prompt: number | null;
  /** `null` while unknown: no server, or the check failed (it is repeated). */
  reasoning: ReasoningSupport | null;
};

export type ReasoningSupport = {
  /** Modes the server's template accepts; empty: no switcher. */
  modes: ReasoningMode[];
  /** The reasoning limit works (checked build of our own server). */
  budget: boolean;
};

export type ChatEvent =
  | ({ type: "started"; requestId: number } & Begun)
  | { type: "delta"; requestId: number; seq: number; content: string | null; reasoning: string | null }
  | { type: "finished"; requestId: number; message: Message | null; error: IpcError | null };

/** Emitted (start and end only, no tokens) so the indicator survives a WebView reload. */
export const CHAT_EVENT = "chat-generation";

type Rec = Record<string, unknown>;
const isRecord = (v: unknown): v is Rec => typeof v === "object" && v !== null && !Array.isArray(v);
const isString = (v: unknown): v is string => typeof v === "string";
const isBool = (v: unknown): v is boolean => typeof v === "boolean";
const isId = (v: unknown): v is number => typeof v === "number" && Number.isSafeInteger(v) && v > 0;
const isCount = (v: unknown): v is number => typeof v === "number" && Number.isSafeInteger(v) && v >= 0;
const isFiniteNumber = (v: unknown): v is number => typeof v === "number" && Number.isFinite(v);
function nullable<T>(value: unknown, check: (v: unknown) => v is T): value is T | null {
  return value === null || check(value);
}
function parseList<T>(value: unknown, parse: (item: unknown) => T | null): T[] | null {
  if (!Array.isArray(value)) return null;
  const out: T[] = [];
  for (const item of value) {
    const parsed = parse(item);
    if (parsed === null) return null;
    out.push(parsed);
  }
  return out;
}

export function parseConversation(v: unknown): ConversationSummary | null {
  if (
    !isRecord(v) ||
    !isId(v.id) ||
    !isString(v.title) ||
    !isBool(v.titleIsAuto) ||
    !nullable(v.reasoningMode, isReasoningMode) ||
    !isString(v.createdAt) ||
    !isString(v.updatedAt)
  )
    return null;
  return {
    id: v.id,
    title: v.title,
    titleIsAuto: v.titleIsAuto,
    reasoningMode: v.reasoningMode,
    createdAt: v.createdAt,
    updatedAt: v.updatedAt,
  };
}

function parseUsage(v: unknown): Usage | null {
  if (
    !isRecord(v) ||
    !isCount(v.promptTokens) ||
    !isCount(v.completionTokens) ||
    !nullable(v.cachedTokens, isCount)
  )
    return null;
  return { promptTokens: v.promptTokens, completionTokens: v.completionTokens, cachedTokens: v.cachedTokens };
}

export function parseMessage(v: unknown): Message | null {
  if (!isRecord(v)) return null;
  const usage = v.usage === null ? null : parseUsage(v.usage);
  if (
    !isId(v.id) ||
    !isId(v.conversationId) ||
    !nullable(v.parentId, isId) ||
    (v.role !== "user" && v.role !== "assistant") ||
    !isString(v.content) ||
    !nullable(v.reasoning, isString) ||
    !(MESSAGE_STATUSES as readonly unknown[]).includes(v.status) ||
    !nullable(v.finishReason, isString) ||
    !nullable(v.errorCode, isString) ||
    !nullable(v.modelLabel, isString) ||
    (v.usage !== null && usage === null) ||
    !nullable(v.ctxSize, isCount) ||
    !nullable(v.decodeTps, isFiniteNumber) ||
    !nullable(v.reasoningMs, isCount) ||
    !nullable(v.ttftMs, isCount) ||
    !nullable(v.answerMs, isCount) ||
    !nullable(v.promptTps, isFiniteNumber) ||
    !nullable(v.promptMs, isCount) ||
    !nullable(v.promptN, isCount) ||
    !nullable(v.draftN, isCount) ||
    !nullable(v.draftAccepted, isCount) ||
    !nullable(v.reasoningMode, isReasoningMode) ||
    !nullable(v.reasoningBudget, isCount) ||
    !isString(v.createdAt) ||
    !isId(v.version) ||
    !isId(v.versionCount) ||
    !nullable(v.prevVersionId, isId) ||
    !nullable(v.nextVersionId, isId) ||
    !isBool(v.inContext)
  )
    return null;
  return {
    id: v.id,
    conversationId: v.conversationId,
    parentId: v.parentId,
    role: v.role,
    content: v.content,
    reasoning: v.reasoning,
    status: v.status as MessageStatus,
    finishReason: v.finishReason,
    errorCode: v.errorCode,
    modelLabel: v.modelLabel,
    usage,
    ctxSize: v.ctxSize,
    decodeTps: v.decodeTps,
    reasoningMs: v.reasoningMs,
    ttftMs: v.ttftMs,
    answerMs: v.answerMs,
    promptTps: v.promptTps,
    promptMs: v.promptMs,
    promptN: v.promptN,
    draftN: v.draftN,
    draftAccepted: v.draftAccepted,
    reasoningMode: v.reasoningMode,
    reasoningBudget: v.reasoningBudget,
    createdAt: v.createdAt,
    version: v.version,
    versionCount: v.versionCount,
    prevVersionId: v.prevVersionId,
    nextVersionId: v.nextVersionId,
    inContext: v.inContext,
  };
}

function parseCursor(v: unknown): ListCursor | null {
  if (!isRecord(v) || !isString(v.updatedAt) || !isId(v.id)) return null;
  return { updatedAt: v.updatedAt, id: v.id };
}

export function parseConversationPage(v: unknown): ConversationPage | null {
  if (!isRecord(v)) return null;
  const items = parseList(v.items, parseConversation);
  const nextCursor = v.nextCursor === null ? null : parseCursor(v.nextCursor);
  if (items === null || (v.nextCursor !== null && nextCursor === null)) return null;
  return { items, nextCursor };
}

function parseHit(v: unknown): SearchHit | null {
  if (
    !isRecord(v) ||
    !isId(v.conversationId) ||
    !isString(v.title) ||
    !nullable(v.messageId, isId) ||
    !nullable(v.snippet, isString) ||
    !isString(v.updatedAt)
  )
    return null;
  return {
    conversationId: v.conversationId,
    title: v.title,
    messageId: v.messageId,
    snippet: v.snippet,
    updatedAt: v.updatedAt,
  };
}

export const parseSearchHits = (v: unknown): SearchHit[] | null => parseList(v, parseHit);

export function parseBranchPage(v: unknown): BranchPage | null {
  if (!isRecord(v) || !isBool(v.hasEarlier)) return null;
  const messages = parseList(v.messages, parseMessage);
  return messages === null ? null : { messages, hasEarlier: v.hasEarlier };
}

export function parseOpened(v: unknown): Opened | null {
  if (!isRecord(v) || !nullable(v.focusMessageId, isId)) return null;
  const page = parseBranchPage(v);
  const conversation = parseConversation(v.conversation);
  if (page === null || conversation === null) return null;
  return { ...page, conversation, focusMessageId: v.focusMessageId };
}

function parseBegun(v: Rec): Begun | null {
  const conversation = parseConversation(v.conversation);
  const userMessage = v.userMessage === null ? null : parseMessage(v.userMessage);
  const assistantMessage = parseMessage(v.assistantMessage);
  if (conversation === null || assistantMessage === null || (v.userMessage !== null && userMessage === null))
    return null;
  return { conversation, userMessage, assistantMessage };
}

export function parseStarted(v: unknown): Started | null {
  if (!isRecord(v) || !isCount(v.requestId)) return null;
  const begun = parseBegun(v);
  return begun === null ? null : { requestId: v.requestId, ...begun };
}

export function parseChatEvent(v: unknown): ChatEvent | null {
  if (!isRecord(v) || !isCount(v.requestId)) return null;
  switch (v.type) {
    case "started": {
      const begun = parseBegun(v);
      return begun === null ? null : { type: "started", requestId: v.requestId, ...begun };
    }
    case "delta":
      if (!isCount(v.seq) || !nullable(v.content, isString) || !nullable(v.reasoning, isString)) return null;
      return {
        type: "delta",
        requestId: v.requestId,
        seq: v.seq,
        content: v.content,
        reasoning: v.reasoning,
      };
    case "finished": {
      const message = v.message === null ? null : parseMessage(v.message);
      if (v.message !== null && message === null) return null;
      const error = v.error === null ? null : toIpcError(v.error);
      return { type: "finished", requestId: v.requestId, message, error };
    }
    default:
      return null;
  }
}

export function parseActive(v: unknown): ActiveGeneration | null | undefined {
  if (v === null) return null;
  if (
    !isRecord(v) ||
    !isCount(v.requestId) ||
    !nullable(v.conversationId, isId) ||
    !nullable(v.assistantMessageId, isId)
  )
    return undefined;
  return {
    requestId: v.requestId,
    conversationId: v.conversationId,
    assistantMessageId: v.assistantMessageId,
  };
}

export function parseContextInfo(v: unknown): ContextInfo | null {
  if (!isRecord(v) || !nullable(v.limit, isCount) || !nullable(v.prompt, isCount)) return null;
  if (v.reasoning === null) return { limit: v.limit, prompt: v.prompt, reasoning: null };
  if (!isRecord(v.reasoning) || typeof v.reasoning.budget !== "boolean") return null;
  const modes = parseList(v.reasoning.modes, (m) => (isReasoningMode(m) ? m : null));
  if (modes === null) return null;
  return { limit: v.limit, prompt: v.prompt, reasoning: { modes, budget: v.reasoning.budget } };
}

const parseUnit = (v: unknown): true | null => (v === null ? true : null);

async function call<T>(
  command: string,
  parse: (value: unknown) => T | null | undefined,
  args?: Record<string, unknown>,
): Promise<IpcResult<T>> {
  let raw: unknown;
  try {
    raw = await invoke<unknown>(command, args);
  } catch (reason: unknown) {
    return { ok: false, error: toIpcError(reason) };
  }
  const value = parse(raw);
  if (value === undefined || (value === null && raw !== null)) {
    return { ok: false, error: { code: "INVALID_RESPONSE", message: `unexpected response from ${command}` } };
  }
  return { ok: true, value: value as T };
}

export const chatList = (cursor: ListCursor | null) =>
  call("chat_list", parseConversationPage, { cursor, limit: 50 });
export const chatSearch = (query: string) => call("chat_search", parseSearchHits, { query });
export const chatOpen = (conversationId: number, focusMessageId: number | null = null) =>
  call("chat_open", parseOpened, { conversationId, focusMessageId });
export const chatLoadEarlier = (conversationId: number, beforeMessageId: number) =>
  call("chat_load_earlier", parseBranchPage, { conversationId, beforeMessageId });
export const chatRename = (conversationId: number, title: string) =>
  call("chat_rename", parseConversation, { conversationId, title });
export const chatDelete = (conversationId: number) => call("chat_delete", parseUnit, { conversationId });
export const chatSelectVersion = (messageId: number) =>
  call("chat_select_version", parseOpened, { messageId });
export const chatCancel = (requestId: number) => call("chat_cancel", parseUnit, { requestId });
export const chatActive = () => call<ActiveGeneration | null>("chat_active", parseActive);
export const chatContext = (conversationId: number | null, draft: string, reasoningMode: ReasoningMode) =>
  call("chat_context", parseContextInfo, { conversationId, draft, reasoningMode });
export const chatSetReasoningMode = (conversationId: number, reasoningMode: ReasoningMode) =>
  call("chat_set_reasoning_mode", parseConversation, { conversationId, reasoningMode });
export const setDefaultReasoningMode = (reasoningMode: ReasoningMode): Promise<IpcResult<Settings>> =>
  call("settings_set_default_reasoning_mode", parseSettings, { reasoningMode });
export const openExternalUrl = (url: string) => call("open_external_url", parseUnit, { url });
export const setLastConversation = (conversationId: number | null): Promise<IpcResult<Settings>> =>
  call("set_last_conversation", parseSettings, { conversationId });

/** What a generation request asks for. */
export type GenerationRequest =
  | { kind: "send"; conversationId: number | null; text: string }
  | { kind: "edit"; userMessageId: number; text: string }
  | { kind: "regenerate"; assistantMessageId: number };

/**
 * Starts a generation. Events arrive on a channel of this request only, so
 * events of an older request can never be mistaken for this one; they may come
 * before the command's own result.
 */
export type ReasoningChoice = {
  mode: ReasoningMode;
  /** The user agreed to reason without a working limit on short room (Р6). */
  allowUnlimited: boolean;
};

export function startGeneration(
  request: GenerationRequest,
  { mode: reasoningMode, allowUnlimited: allowUnlimitedReasoning }: ReasoningChoice,
  onEvent: (event: ChatEvent) => void,
): Promise<IpcResult<Started>> {
  const channel = new Channel<unknown>();
  channel.onmessage = (raw) => {
    const event = parseChatEvent(raw);
    if (event !== null) onEvent(event);
  };
  switch (request.kind) {
    case "send":
      return call("chat_send", parseStarted, {
        conversationId: request.conversationId,
        text: request.text,
        reasoningMode,
        allowUnlimitedReasoning,
        onEvent: channel,
      });
    case "edit":
      return call("chat_edit", parseStarted, {
        userMessageId: request.userMessageId,
        text: request.text,
        reasoningMode,
        allowUnlimitedReasoning,
        onEvent: channel,
      });
    case "regenerate":
      return call("chat_regenerate", parseStarted, {
        assistantMessageId: request.assistantMessageId,
        reasoningMode,
        allowUnlimitedReasoning,
        onEvent: channel,
      });
  }
}
