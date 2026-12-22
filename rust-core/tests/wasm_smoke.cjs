// Run against the actual wasm32 module. Native tests have a wider usize.
const assert = require("node:assert/strict");
const core = require(require("node:path").resolve(process.argv[2]));

for (const assemble of [core.assemble_pipeline, core.assemble_pipeline64]) {
  const cpu = assemble("li a0, 9\njalr a1, 2(zero)\nli a2, 7");
  cpu.run_to_completion(50);
  const fault = cpu.snapshot();
  assert.match(fault.halt.message, /misaligned/);
  assert.deepEqual(fault.registers.slice(10, 13).map(BigInt), [9n, 0n, 0n]);
  assert.equal(cpu.step_back(), true);
  cpu.step_cycle();
  assert.deepEqual(cpu.snapshot(), fault);
  cpu.reset();
  assert.equal(cpu.snapshot().cycle, 0);
  cpu.free();
}

// At 2^34 bytes the instruction index is 2^32. Truncating to wasm32's
// pointer width used to fetch the first instruction and loop forever.
const high = core.assemble_pipeline64("li t0, 0x400000000\njr t0\nli a0, 99");
high.run_to_completion(50);
const end = high.snapshot();
assert.equal(end.halt.kind, "complete");
assert.equal(BigInt(end.registers[5]), 1n << 34n);
assert.equal(BigInt(end.registers[10]), 0n);
high.free();
