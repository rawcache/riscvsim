// Run from the repository root with Playwright and Chromium installed.
// The CLI serves its embedded HTML, so this also tests the packaged assets.
const assert = require("node:assert/strict");
const { spawn } = require("node:child_process");
const { mkdtempSync, rmSync, writeFileSync } = require("node:fs");
const { tmpdir } = require("node:os");
const { join } = require("node:path");
const { chromium } = require("playwright");

function address(server) {
  return new Promise((resolve, reject) => {
    const timer = setTimeout(() => reject(new Error("Server did not start")), 10000);
    let output = "";
    server.once("error", reject);
    server.once("exit", () => {
      clearTimeout(timer);
      reject(new Error(output || "Server stopped before startup"));
    });
    for (const stream of [server.stdout, server.stderr]) {
      stream.on("data", (chunk) => {
        output += chunk;
        const url = output.match(/http:\/\/127\.0\.0\.1:\d+\//);
        if (url) {
          clearTimeout(timer);
          resolve(url[0]);
        }
      });
    }
  });
}

async function check(browser, source, bits, width) {
  const server = spawn(process.argv[2] || "cli/target/release/riscvsim",
    ["serve", source, "--no-open", "--port", "0", "--xlen=" + bits],
    { env: { ...process.env, RISCVSIM_NO_UPDATE_CHECK: "1", NO_COLOR: "1" } });
  const page = await browser.newPage({ viewport: { width, height: 840 } });
  try {
    const url = await address(server);
    const errors = [];
    page.setDefaultTimeout(8000);
    page.on("pageerror", (error) => errors.push(error.message));
    page.on("response", (res) => { if (res.status() >= 400) errors.push(res.url()); });
    await page.route("**/*", (route) => {
      if (route.request().url().startsWith(url)) return route.continue();
      errors.push(route.request().url());
      return route.abort();
    });
    await page.goto(url);
    const snapshot = () => page.evaluate(async () => (await fetch("/api/snapshot")).json());
    const click = async (id, [field, value]) => {
      await page.click("#btn" + id);
      const deadline = Date.now() + 8000;
      do {
        const state = await snapshot();
        if (state[field] === value) return state;
        await new Promise((resolve) => setTimeout(resolve, 75));
      } while (Date.now() < deadline);
      throw new Error(id + " did not reach " + field + "=" + value);
    };
    await click("Step", ["cycle", 1]);
    assert.equal(await page.textContent("#taskLabel"), "answer.s");
    assert.equal(await page.evaluate(() => document.body.scrollWidth), width);
    await click("StepBack", ["cycle", 0]);
    const result = await click("Run", ["halted", true]);
    assert.equal(result.halt.kind, "complete");
    assert.equal(BigInt(result.registers[10]), bits === 64 ? 1n << 40n : 42n);
    await click("ResetTool", ["cycle", 0]);
    assert.equal(BigInt((await snapshot()).registers[10]), 0n);
    assert.deepEqual(errors, []);
    console.log("Passed RV" + bits, width + "px");
  } finally {
    server.kill();
    await page.close();
  }
}

async function main() {
  const browser = await chromium.launch();
  const dir = mkdtempSync(join(tmpdir(), "riscvsim-"));
  try {
    const file = join(dir, "answer.s");
    for (const bits of [32, 64]) {
      writeFileSync(file, bits === 32 ? "li a0, 42\n" : "li a0, 1\nslli a0, a0, 40\n");
      for (const width of [1380, 390]) await check(browser, file, bits, width);
    }
  } finally {
    rmSync(dir, { recursive: true });
    await browser.close();
  }
}

main().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
