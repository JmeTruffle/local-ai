import type { ReasoningMode } from "@/shared/ipc/dto";

/** Names and one-line hints of the reasoning modes (plan, section 6.4). */
export const REASONING_MODE_INFO: Record<ReasoningMode, { label: string; hint: string }> = {
  fast: { label: "Быстрый", hint: "без рассуждения, сразу ответ" },
  normal: { label: "Обычный", hint: "быстрее, короче рассуждение" },
  deep: { label: "Глубокий", hint: "точнее, дольше" },
};

/** Room the answer should have after the reasoning, tokens (Р6, the same as in Rust). */
export const ANSWER_RESERVE = 2048;
