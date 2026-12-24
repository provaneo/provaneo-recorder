// ILLUSTRATION, NOT A RECOMMENDATION. See the note in 00-tools.cedar.
//
// The two rules here are about the things a call LANDS IN rather than the call itself,
// which is what the entity hierarchy is for: a tool is served by a server, and that
// server sits in one of your estates. Neither rule names a tool, so both go on deciding
// for tools that did not exist when they were written. That is the whole reason the
// hierarchy is in the model, and the reason a receipt records the estate and the server
// beside the tool.

@id("estates.production.read-only-for-agents")
forbid(
  principal,
  action == Action::"call",
  resource in Estate::"production"
) when {
  principal.type != "human" && resource.name != "read_file"
};

// A server's identifier is its estate and its name joined with a slash, because two
// estates may each have a server called the same thing and a rule about one of them must
// not quietly cover the other.
@id("estates.the-payments-server-needs-a-named-human")
forbid(
  principal,
  action == Action::"call",
  resource in Resource::"production/payments-api"
) unless {
  principal.type == "human" && principal has idp
};
