// ILLUSTRATION, NOT A RECOMMENDATION. See the note in 00-tools.cedar.

@id("payments.send.under-a-named-human")
@obligation("notify_finance_channel, retain_7y")
permit(
  principal,
  action == Action::"call",
  resource
) when {
  resource.name == "payment.send" && principal.type == "human"
};
