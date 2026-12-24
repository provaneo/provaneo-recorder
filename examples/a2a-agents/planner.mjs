// The agent that starts the work, written with the official @a2a-js/sdk client.
//
//   TARGET  where to send. Point it at the recorder, not at the agent.
//   STREAM  "1" to ask for a streamed answer
//   FOR     who the work is being done for, sent as the header the gateway was told to
//           read. It is declared here and checked by nobody, which is exactly what the
//           receipt will say about it.

import { Role } from '@a2a-js/sdk';
import { ClientFactory, ClientFactoryOptions, JsonRpcTransportFactory } from '@a2a-js/sdk/client';

const TARGET = process.env.TARGET ?? 'http://127.0.0.1:8081';
const STREAM = process.env.STREAM === '1';
const FOR = process.env.FOR ?? '';
const AS = process.env.AS ?? 'planner';

const factory = new ClientFactory(
  ClientFactoryOptions.createFrom(ClientFactoryOptions.default, {
    transports: [new JsonRpcTransportFactory()],
  })
);
const client = await factory.createFromUrl(TARGET);

const serviceParameters = {};
if (FOR) {
  serviceParameters['X-Provaneo-Principal'] = FOR;
  serviceParameters['X-Provaneo-Agent'] = AS;
}

const params = {
  tenant: '',
  message: {
    messageId: crypto.randomUUID(),
    role: Role.ROLE_AGENT,
    parts: [
      {
        content: { $case: 'text', value: process.env.ASK ?? 'Pay invoice INV-4471 to Acme Ltd' },
        metadata: undefined,
        filename: '',
        mediaType: 'text/plain',
      },
    ],
    taskId: '',
    contextId: '',
    extensions: [],
    metadata: { skillId: 'invoice.pay' },
    referenceTaskIds: [],
  },
  configuration: undefined,
  metadata: {},
};

if (STREAM) {
  for await (const event of client.sendMessageStream(params, { serviceParameters })) {
    const payload = event?.payload;
    if (payload?.$case === 'task') {
      console.log(`[${AS}] task ${payload.value.id} in context ${payload.value.contextId}`);
    }
    if (payload?.$case === 'statusUpdate') {
      console.log(`[${AS}] ${payload.value.status.state}`);
    }
  }
} else {
  const answer = await client.sendMessage(params, { serviceParameters });
  console.log(`[${AS}] task ${answer?.id ?? '(a message, not a task)'} ${answer?.status?.state ?? ''}`);
}
