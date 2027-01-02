# Connector reach guides

One page per estate, in plain words: what the switch-off does, what it does not reach,
what undoes it, what can be read back afterwards, and the least the runner needs to be
allowed to do.

FR-S-14 asks for these, and the reason is commercial as much as it is legal. A security
buyer who reads "revokes everything" stops trusting the rest of the page. A buyer who
reads the sentence about a token already in flight concludes that somebody has actually
built it.

Each page's reach sentences are the same sentences the connector declares in code, so a
page and a receipt cannot drift apart.

| Estate | Page |
| --- | --- |
| Okta | [okta.md](okta.md), [okta-live-test.md](okta-live-test.md) |
| Microsoft Entra | [entra.md](entra.md) |
| AWS IAM and Roles Anywhere | [aws-iam.md](aws-iam.md), [aws-iam-live-test.md](aws-iam-live-test.md) |
| GitHub | [github.md](github.md), [github-live-test.md](github-live-test.md) |
| Slack | [slack.md](slack.md), [slack-live-test.md](slack-live-test.md) |

There is no status column, and that is deliberate. `provaneo-recorder switch systems`
prints which systems a build can reach and which are still coming soon, and it is the only
thing that answers it. This table carried its own copy and went stale: it said nothing
about GitHub or Slack, whose pages had been sitting beside it, and nothing about the MCP
gateway at all.

A connector becomes available when it has passed the shared test set and has been run
against a live account of that kind. A run against a local stand-in does not count, because
a stand-in proves our code and not the API it stands in for. Coming soon means the
connector can be seen and is in no plan, dry run included.
