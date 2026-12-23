import type { ContextInfo } from "@/shared/ipc/chat";
import type { ReasoningMode } from "@/shared/ipc/dto";

/** Names and one-line hints of the reasoning modes (plan, section 6.4). */
export const REASONING_MODE_INFO: Record<ReasoningMode, { label: string; hint: string }> = {
  fast: { label: "Быстрый", hint: "без рассуждения, сразу ответ" },
  normal: { label: "Обычный", hint: "быстрее, короче рассуждение" },
  deep: { label: "Глубокий", hint: "точнее, дольше" },
};

/** Room the answer should have after the reasoning, tokens (Р6, the same as in Rust). */
export const ANSWER_RESERVE = 2048;

/** Room a mode that reasons may take without a working limit (Р6, the same as in Rust). */
export const UNLIMITED_REASONING_ALLOWANCE = 6144;

/**
 * The server has no working reasoning limit and the room is short or unknown:
 * sending this mode will ask for consent (Rust decides; this only warns early).
 */
export function unlimitedReasoningWarning(info: ContextInfo | null, mode: ReasoningMode): string | null {
  if (mode === "fast" || info?.reasoning == null || info.reasoning.budget) return null;
  if (info.reasoning.modes.length === 0) return null;
  const room = info.limit !== null && info.prompt !== null ? info.limit - info.prompt : null;
  if (room !== null && room >= ANSWER_RESERVE + UNLIMITED_REASONING_ALLOWANCE) return null;
  return "Этот сервер не поддерживает лимит рассуждения: рассуждение может занять всё оставшееся место. Перед отправкой будет нужно подтверждение.";
}
