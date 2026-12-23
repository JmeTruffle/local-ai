import { describe, expect, it } from "vitest";
import { codeBlocks, extractCode, parseRustTest, parseUnittest, parseVitest } from "./evaluate.mjs";

describe("extractCode", () => {
  it("takes the last block in a task language", () => {
    const answer = "```bash\nnpm i\n```\ntext\n```ts\nconst a = 1;\n```\n```typescript\nconst b = 2;\n```\n";
    expect(extractCode(answer, ["ts", "typescript"])).toBe("const b = 2;\n");
  });

  it("falls back to a single block without a known language", () => {
    expect(extractCode("```\nx = 1\n```", ["python"])).toBe("x = 1\n");
  });

  it("gives up on several blocks in other languages or none", () => {
    expect(extractCode("```js\n1\n```\n```sh\n2\n```", ["rust"])).toBeNull();
    expect(extractCode("just text", ["rust"])).toBeNull();
  });

  it("keeps inner shorter fences inside a longer one", () => {
    const blocks = codeBlocks("````rust\n/// ```\n/// x\n/// ```\nfn a() {}\n````\n");
    expect(blocks).toEqual([{ lang: "rust", code: "/// ```\n/// x\n/// ```\nfn a() {}\n" }]);
  });
});

describe("test output parsers", () => {
  it("reads unittest results", () => {
    expect(parseUnittest("....\nRan 5 tests in 0.01s\n\nOK\n")).toEqual({ passed: 5, total: 5 });
    expect(parseUnittest("Ran 5 tests in 0.01s\n\nFAILED (failures=1, errors=2)\n")).toEqual({
      passed: 2,
      total: 5,
    });
    expect(parseUnittest("SyntaxError")).toEqual({ passed: 0, total: 0 });
  });

  it("reads rust test results", () => {
    expect(parseRustTest("test result: FAILED. 3 passed; 2 failed; 0 ignored")).toEqual({
      passed: 3,
      total: 5,
    });
    expect(parseRustTest("error[E0425]")).toEqual({ passed: 0, total: 0 });
  });

  it("reads vitest json", () => {
    expect(parseVitest({ numPassedTests: 4, numTotalTests: 6 })).toEqual({ passed: 4, total: 6 });
  });
});
