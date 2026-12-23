// A stand-in for the hosted side, so the shipper can be built and tested without an
// account anywhere. It does the two things ingest must do and nothing else: it checks
// the bearer token, and it deduplicates by receipt_id.
//
//   node examples/ingest-stub.mjs [port] [ledger file]
//
// Environment:
//   INGEST_TOKEN        the bearer token to require, if any
//   INGEST_FAIL_FIRST   answer 503 to this many requests first, to exercise backoff
//   INGEST_REFUSE       answer 401 to everything, to exercise a refusal
import { createServer } from "node:http";
import { appendFileSync, existsSync, readFileSync } from "node:fs";

const port = Number(process.argv[2] ?? 8787);
const ledger = process.argv[3] ?? "run/ledger.jsonl";
const token = process.env.INGEST_TOKEN;
let failFirst = Number(process.env.INGEST_FAIL_FIRST ?? 0);
const refuse = process.env.INGEST_REFUSE === "1";

const seen = new Set();
if (existsSync(ledger)) {
  for (const line of readFileSync(ledger, "utf8").split("\n")) {
    if (line.trim()) seen.add(JSON.parse(line).receipt_id);
  }
}

const answer = (res, status, body) => {
  res.writeHead(status, { "content-type": "application/json" });
  res.end(JSON.stringify(body));
};

createServer((req, res) => {
  let body = "";
  req.on("data", (chunk) => (body += chunk));
  req.on("end", () => {
    if (req.method !== "POST" || !req.url.startsWith("/v1/receipts")) {
      return answer(res, 404, { error: "not found" });
    }
    if (refuse) {
      console.log("401 refused");
      return answer(res, 401, { error: "token expired" });
    }
    if (token && req.headers.authorization !== `Bearer ${token}`) {
      console.log("401 bad token");
      return answer(res, 401, { error: "bad token" });
    }
    if (failFirst > 0) {
      failFirst -= 1;
      console.log(`503 unavailable (${failFirst} more)`);
      return answer(res, 503, { error: "unavailable" });
    }

    let accepted = 0;
    let duplicates = 0;
    for (const line of body.split("\n")) {
      if (!line.trim()) continue;
      let receipt;
      try {
        receipt = JSON.parse(line);
      } catch {
        return answer(res, 400, { error: "a line is not JSON" });
      }
      if (!receipt.receipt_id) return answer(res, 400, { error: "a receipt has no receipt_id" });
      if (seen.has(receipt.receipt_id)) {
        duplicates += 1;
        continue;
      }
      seen.add(receipt.receipt_id);
      appendFileSync(ledger, line + "\n");
      accepted += 1;
    }
    console.log(`200 accepted ${accepted}, duplicates ${duplicates}, held ${seen.size}`);
    answer(res, 200, { accepted, duplicates });
  });
}).listen(port, "127.0.0.1", () => {
  console.log(`ingest stand-in on http://127.0.0.1:${port}/v1/receipts, ledger ${ledger}`);
});
