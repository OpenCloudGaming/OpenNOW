/// <reference types="node" />

import test from "node:test";
import assert from "node:assert/strict";

import { getFreeTierSessionLimitSeconds, getFreeTierWarningStage } from "./sessionWarnings";

test("only TWM Free uses a 30-minute warning timer", () => {
  assert.equal(getFreeTierSessionLimitSeconds("FREE", "TWM"), 1800);
  assert.equal(getFreeTierSessionLimitSeconds("free", " twm "), 1800);
  assert.equal(getFreeTierSessionLimitSeconds("FREE", "NVIDIA"), 3600);
  assert.equal(getFreeTierSessionLimitSeconds("FREE", undefined), 3600);
  assert.equal(getFreeTierSessionLimitSeconds("PERFORMANCE", "TWM"), null);
  assert.equal(getFreeTierSessionLimitSeconds("ULTIMATE", "TWM"), null);
  assert.equal(getFreeTierSessionLimitSeconds(undefined, "TWM"), null);
});

test("TWM skips the opening warning and keeps the 15-minute and final-minute reminders", () => {
  assert.equal(getFreeTierWarningStage(null, 1800, 1800), null);
  assert.equal(getFreeTierWarningStage(901, 900, 1800), "free-tier-15m");
  assert.equal(getFreeTierWarningStage(61, 59, 1800), "free-tier-final-minute");
  assert.equal(getFreeTierWarningStage(1801, 1800, 3600), "free-tier-30m");
});
