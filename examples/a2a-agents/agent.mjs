// One small A2A agent, built with the official @a2a-js/sdk server.
//
// It does two things: it answers a message, and where DOWNSTREAM is set it hands part of
// the work to another agent before answering. That second call is a real A2A call from
// one agent to another, which is the thing the gateway exists to record.
//
//   NAME        the agent's name, as its card publishes it
//   PORT        where it listens
//   DOWNSTREAM  the address it sends its own work to, if any. Point this at the
//               recorder, not at the other agent: that is the whole arrangement.
//   STREAM      "1" to make the downstream call a streaming one
//   PUBLIC_URL  the address callers should use, which is the recorder's. An agent behind
//               a reverse proxy publishes the proxy's address, and this is the same
//               thing: a card that advertised the agent's own port would tell every
//               caller to go around the recorder. The gateway never rewrites a card,
//               because a card can be signed and a rewritten one would not verify.
//
// Nothing here knows the recorder exists. That is the point of the test: the agents are
// written as anybody would write them, and the record is produced by standing in the path.

import express from 'express';
import { AsyncLocalStorage } from 'node:async_hooks';
import { AGENT_CARD_PATH, A2A_PROTOCOL_VERSION, Role, TaskState } from '@a2a-js/sdk';
import {
  AgentEvent,
  DefaultRequestHandler,
  InMemoryTaskStore,
} from '@a2a-js/sdk/server';
import { agentCardHandler, jsonRpcHandler, UserBuilder } from '@a2a-js/sdk/server/express';
import { ClientFactory, ClientFactoryOptions, JsonRpcTransportFactory } from '@a2a-js/sdk/client';

const NAME = process.env.NAME ?? 'agent';
const PORT = Number(process.env.PORT ?? 41241);
const DOWNSTREAM = process.env.DOWNSTREAM ?? '';
const STREAM = process.env.STREAM === '1';
const VERSION = process.env.VERSION ?? '1.4.2';
const PUBLIC_URL = process.env.PUBLIC_URL ?? `http://127.0.0.1:${PORT}/`;

const card = {
  name: NAME,
  description: `${NAME}, one step in a chain of agents.`,
  supportedInterfaces: [
    {
      url: PUBLIC_URL,
      protocolBinding: 'JSONRPC',
      tenant: '',
      protocolVersion: A2A_PROTOCOL_VERSION,
    },
  ],
  provider: { organization: 'Provaneo gateway check', url: 'https://provaneo.com' },
  version: VERSION,
  capabilities: {
    streaming: true,
    pushNotifications: false,
    extensions: [],
    extendedAgentCard: false,
  },
  securitySchemes: {},
  securityRequirements: [],
  defaultInputModes: ['text'],
  defaultOutputModes: ['text'],
  skills: [
    {
      id: process.env.SKILL ?? `${NAME}.work`,
      name: `${NAME} work`,
      description: 'Does one step of the work and hands on what it cannot do itself.',
      tags: ['demo'],
      examples: [],
      inputModes: ['text'],
      outputModes: ['text'],
      securityRequirements: [],
    },
  ],
  documentationUrl: '',
  signatures: [],
};

function text(value) {
  return {
    content: { $case: 'text', value },
    metadata: undefined,
    filename: '',
    mediaType: 'text/plain',
  };
}

// What the caller declared about who this work is for. A real agent forwards it the
// same way, because the next recorder down the line has no other way to know: A2A has
// no field for a human, so the name travels in a header or not at all.
const incoming = new AsyncLocalStorage();

async function delegate(contextId, ownTaskId, instruction) {
  const factory = new ClientFactory(
    ClientFactoryOptions.createFrom(ClientFactoryOptions.default, {
      transports: [new JsonRpcTransportFactory()],
    })
  );
  const client = await factory.createFromUrl(DOWNSTREAM);
  const declared = incoming.getStore() ?? {};
  const serviceParameters = { 'X-Provaneo-Agent': NAME };
  if (declared.principal) {
    serviceParameters['X-Provaneo-Principal'] = declared.principal;
  }
  const params = {
    tenant: '',
    message: {
      messageId: crypto.randomUUID(),
      role: Role.ROLE_AGENT,
      parts: [text(instruction), { ...text(''), content: { $case: 'data', value: { step: 2 } } }],
      taskId: '',
      // The same conversation, and this agent's own task named as the reason for the
      // next one. These two identifiers are the whole of what A2A carries about a
      // delegation, and they are what a chain is rebuilt from later.
      contextId,
      extensions: [],
      metadata: { skillId: process.env.DOWNSTREAM_SKILL ?? 'ledger.post' },
      referenceTaskIds: [ownTaskId],
    },
    configuration: undefined,
    metadata: {},
  };

  if (!STREAM) {
    const answer = await client.sendMessage(params, { serviceParameters });
    return answer?.id ?? 'answered';
  }
  let last = 'answered';
  for await (const event of client.sendMessageStream(params, { serviceParameters })) {
    const payload = event?.payload;
    if (payload?.$case === 'task') {
      last = payload.value.id;
    }
  }
  return last;
}

class Executor {
  cancelled = new Set();

  cancelTask = async (taskId) => {
    this.cancelled.add(taskId);
  };

  async execute(requestContext, eventBus) {
    const { taskId, contextId, userMessage } = requestContext;
    eventBus.publish(
      AgentEvent.task(
        requestContext.task ?? {
          id: taskId,
          contextId,
          status: { state: TaskState.TASK_STATE_SUBMITTED, timestamp: new Date().toISOString() },
          artifacts: [],
          history: [userMessage],
          metadata: userMessage.metadata,
        }
      )
    );
    eventBus.publish(
      AgentEvent.statusUpdate({
        taskId,
        contextId,
        status: { state: TaskState.TASK_STATE_WORKING, timestamp: new Date().toISOString() },
        metadata: {},
      })
    );

    let note = `${NAME} did the work`;
    if (DOWNSTREAM) {
      const downstreamTask = await delegate(contextId, taskId, `${NAME} needs step two`);
      note = `${NAME} handed step two on, which became ${downstreamTask}`;
    }
    console.log(`[${NAME}] ${note} (task ${taskId}, context ${contextId})`);

    eventBus.publish(
      AgentEvent.statusUpdate({
        taskId,
        contextId,
        status: {
          state: TaskState.TASK_STATE_COMPLETED,
          timestamp: new Date().toISOString(),
          message: {
            role: Role.ROLE_AGENT,
            messageId: crypto.randomUUID(),
            parts: [text(note)],
            taskId,
            contextId,
            extensions: [],
            metadata: {},
            referenceTaskIds: [],
          },
        },
        metadata: {},
      })
    );
  }
}

const requestHandler = new DefaultRequestHandler(card, new InMemoryTaskStore(), new Executor());
const app = express();
app.use((req, _res, next) => {
  incoming.run({ principal: req.headers['x-provaneo-principal'] }, next);
});
app.use(`/${AGENT_CARD_PATH}`, agentCardHandler({ agentCardProvider: requestHandler }));
app.use(jsonRpcHandler({ requestHandler, userBuilder: UserBuilder.noAuthentication }));
app.listen(PORT, '127.0.0.1', () => {
  console.log(`[${NAME}] listening on http://127.0.0.1:${PORT}${DOWNSTREAM ? `, delegating through ${DOWNSTREAM}` : ''}`);
});
