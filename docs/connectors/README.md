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

| Estate | Status | Page |
| --- | --- | --- |
| Okta | Available | [okta.md](okta.md), [okta-live-test.md](okta-live-test.md) |
| Microsoft Entra | Coming soon | [entra.md](entra.md) |
| AWS IAM and Roles Anywhere | Available, except Roles Anywhere | [aws-iam.md](aws-iam.md), [aws-iam-live-test.md](aws-iam-live-test.md) |

Coming soon means the connector can be seen and cannot be connected or used in a
switch-off. A connector becomes available when it has passed the shared test set and has
been run against a live account of that kind. A run against a local mock does not count,
because a mock proves our code and not the API it stands in for.
