const UNITS: Record<string, number> = { d: 86_400_000, h: 3_600_000, m: 60_000, s: 1000, ms: 1 };
const ORDER = ["d", "h", "m", "s", "ms"];

export function parseDuration(input: string): number {
  const text = input.trim();
  if (text === "") throw new SyntaxError("empty duration");
  const part = /(\d+(?:\.\d+)?)(ms|d|h|m|s)\s*/y;
  let total = 0;
  let last = -1;
  let index = 0;
  while (index < text.length) {
    part.lastIndex = index;
    const match = part.exec(text);
    if (!match) throw new SyntaxError(`invalid duration at ${index}`);
    const unit = match[2] as string;
    const order = ORDER.indexOf(unit);
    if (order <= last) throw new SyntaxError("units must be unique and in descending order");
    last = order;
    total += Number(match[1]) * (UNITS[unit] as number);
    index = part.lastIndex;
  }
  return Math.round(total);
}
