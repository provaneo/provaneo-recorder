// ILLUSTRATION, NOT A RECOMMENDATION.
//
// These rules exist so that the engine has something to run and a reader has something
// to copy the shape of. They are not a starting point, a baseline or a best practice,
// and nothing in this project loads them. The rules that decide anything are the ones
// the customer writes.

@id("tools.file-writes.by-the-reporting-agent")
permit(
  principal,
  action == Action::"call",
  resource
) when {
  resource.name == "write_file" && context.agent.name == "example-agent"
};

@id("tools.user-deletion.never-from-an-agent")
forbid(
  principal,
  action,
  resource
) when {
  resource.name == "delete_user"
};
