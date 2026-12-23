// Writes a bundle of N rules into a directory, for measuring evaluation latency against
// a bundle the size the specification talks about. The rules are deliberately dull: the
// point is the size of the set, not what is in it.
// Usage: node examples/make-large-bundle.mjs <directory> [count]
import { mkdirSync, writeFileSync, copyFileSync } from "node:fs";
import { join } from "node:path";

const [, , dir, countArg] = process.argv;
if (!dir) {
  console.error("usage: node examples/make-large-bundle.mjs <directory> [count]");
  process.exit(2);
}
const count = Number(countArg ?? 500);

mkdirSync(join(dir, "policies"), { recursive: true });
copyFileSync("examples/policy-bundle/schema.cedarschema", join(dir, "schema.cedarschema"));

let rules = "// Generated for measurement. Not an illustration of anything.\n\n";
for (let i = 0; i < count; i++) {
  rules += `@id("generated.rule-${i}")\npermit(principal, action == Action::"call", resource)\nwhen { resource.name == "tool_${i}" && context.agent.name == "agent_${i}" };\n\n`;
}
writeFileSync(join(dir, "policies/generated.cedar"), rules);
writeFileSync(
  join(dir, "bundle.json"),
  JSON.stringify(
    {
      schema: "policy-bundle/v1",
      bundle_id: "generated-bundle",
      version: String(count),
      default: "deny",
      entity_schema: "schema.cedarschema",
      policies: ["policies/generated.cedar"],
    },
    null,
    2,
  ) + "\n",
);
console.log(`wrote ${count} rules to ${dir}`);
