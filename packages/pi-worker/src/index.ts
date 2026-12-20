import { readFileSync } from "node:fs";
import { Ajv2020 } from "ajv/dist/2020.js";

// Both src/ and dist/ resolve the same checked-in contract, independent of cwd.
const contract = new URL("../../../contracts/bridge.v1.schema.json", import.meta.url);
const schema = JSON.parse(readFileSync(contract, "utf8"));
const validate = new Ajv2020().compile(schema);

/** Structural validation only. Sequence, identity and authorization belong to the harness. */
export function matchesBridgeV1(frame: unknown): boolean {
  return validate(frame);
}

export function isHostFrame(frame: unknown): boolean {
  return matchesBridgeV1(frame) && typeof frame === "object" && frame !== null
    && "from" in frame && frame.from === "rust";
}
