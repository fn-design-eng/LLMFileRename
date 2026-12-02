// 模擬 ACP アダプター（テスト用）。LLMFR_ADAPTER_KIND=claude|codex で挙動を切り替える。
// プロンプト中の「MODE:xxx」で動作を選ぶ。表明に失敗すると終了コード 1 で落ち、テストが失敗する。
import { createInterface } from 'node:readline';
import assert from 'node:assert/strict';
import { statSync, readdirSync, readFileSync } from 'node:fs';
import { join } from 'node:path';

const kind = process.env.LLMFR_ADAPTER_KIND;
assert.ok(kind === 'claude' || kind === 'codex');

const state = { model: 'default', effort: 'default', mode: 'default', session: 0, mcp: null, cwd: null, sessionId: null, stalled: null };
const out = (message) => console.log(JSON.stringify({ jsonrpc: '2.0', ...message }));
const send = (id, result) => out({ id, result });
const fail = (id, code, message) => out({ id, error: { code, message } });
const usage = (sessionId, model) => out({ method: 'session/update', params: {
  sessionId, update: { sessionUpdate: 'usage_update', used: 10, size: 1000, _meta: { '_claude/model': model } } } });
const pending = new Map();
let agentRequestId = 9000;
const askClient = (method, params) => new Promise((resolve) => {
  const id = ++agentRequestId;
  pending.set(id, resolve);
  out({ id, method, params });
});

const claudeModels = [
  { value: 'default', name: 'Default', description: 'mock default' },
  { value: 'haiku', name: 'Haiku', description: 'mock haiku' },
  { value: 'nofx', name: 'No effort', description: 'model without effort' },
];
const effortsFor = (model) => {
  if (model === 'nofx') return null;
  return model === 'haiku' ? ['default', 'low', 'medium'] : ['default', 'low', 'medium', 'high'];
};
const claudeOptions = () => {
  const options = [
    { id: 'mode', category: 'mode', type: 'select', currentValue: 'default', options: [{ value: 'default', name: 'Manual' }] },
    { id: 'model', category: 'model', type: 'select', currentValue: state.model, options: claudeModels },
  ];
  const efforts = effortsFor(state.model);
  if (efforts) {
    options.push({ id: 'effort', category: 'thought_level', type: 'select', currentValue: state.effort,
      options: efforts.map((value) => ({ value, name: value })) });
  }
  return options;
};
const codexModels = ['gpt-m1', 'gpt-m2'];
const codexOptions = () => [
  { id: 'mode', category: 'mode', type: 'select', currentValue: state.mode === 'default' ? 'agent' : state.mode,
    options: ['read-only', 'workspace-write', 'agent'].map((value) => ({ value, name: value })) },
  { id: 'model', category: 'model', type: 'select', currentValue: state.model === 'default' ? 'gpt-m1' : state.model,
    options: codexModels.map((value) => ({ value, name: value.toUpperCase(), description: `desc ${value}` })) },
];
const codexResult = (sessionId) => ({
  sessionId,
  models: {
    currentModelId: 'gpt-m1[high]',
    availableModels: codexModels.flatMap((m) => ['low', 'medium', 'high'].map((e) => ({
      modelId: `${m}[${e}]`, name: `${m} (${e})`, description: `desc ${m}` }))),
  },
  configOptions: codexOptions(),
});

const lines = createInterface({ input: process.stdin });
lines.on('line', (line) => {
  handle(JSON.parse(line)).catch((error) => { console.error('MOCK FAILURE', error); process.exit(1); });
});

async function handle(message) {
  const { id, method, params } = message;
  if (!method) { pending.get(id)?.(message.result); pending.delete(id); return; }
  switch (method) {
    case 'initialize':
      assert.equal(params.clientCapabilities.terminal, false);
      assert.equal(params.clientCapabilities.fs.readTextFile, false);
      assert.equal(params.clientCapabilities.fs.writeTextFile, false);
      send(id, { protocolVersion: 1, agentCapabilities: { mcpCapabilities: { http: true }, promptCapabilities: { image: true } } });
      break;
    case 'session/new': {
      // API 料金につながる環境変数は、渡されていないこと。
      const bedrock = process.env.CLAUDE_CODE_USE_BEDROCK === '1';
      const forbidden = kind === 'claude' ? ['ANTHROPIC_API_KEY', 'ANTHROPIC_AUTH_TOKEN', 'ANTHROPIC_BASE_URL'] : ['OPENAI_API_KEY', 'CODEX_API_KEY', 'OPENAI_BASE_URL'];
      for (const key of forbidden) {
        assert.equal(process.env[key], undefined, `${key} must not be passed`);
      }
      if (kind === 'codex') {
        // 専用の CODEX_HOME（ユーザーの MCP・プラグイン・AGENTS.md を読まない設定）が渡されていること。
        assert.ok(process.env.CODEX_HOME, 'CODEX_HOME must be set');
        assert.ok(process.env.CODEX_PATH);
        const config = readFileSync(join(process.env.CODEX_HOME, 'config.toml'), 'utf8');
        assert.match(config, /project_doc_max_bytes = 0/);
        assert.doesNotMatch(config, /mcp_servers/);
      }
      if (bedrock) {
        assert.equal(process.env.AWS_PROFILE, 'mock-sso-profile');
        assert.equal(process.env.AWS_REGION, 'us-east-1');
        assert.equal(process.env.ANTHROPIC_MODEL, 'opaque-profile-17');
        assert.equal(process.env.ANTHROPIC_DEFAULT_HAIKU_MODEL, 'small-profile-1');
        assert.equal(process.env.AWS_EC2_METADATA_DISABLED, 'true');
        assert.equal(process.env.AWS_ACCESS_KEY_ID, undefined);
        assert.equal(params._meta.claudeCode.options.model, 'opaque-profile-17');
      } else {
        assert.equal(process.env.CLAUDE_CODE_USE_BEDROCK, undefined);
        assert.equal(process.env.ANTHROPIC_MODEL, undefined);
      }
      // セッションの作業フォルダーは毎回新しい空のフォルダー。
      assert.ok(statSync(params.cwd).isDirectory());
      assert.deepEqual(readdirSync(params.cwd), []);
      assert.notEqual(params.cwd, state.cwd);
      state.cwd = params.cwd;
      state.mcp = params.mcpServers[0] ?? null;
      state.model = 'default'; state.effort = 'default'; state.mode = 'default';
      if (kind === 'claude') {
        assert.deepEqual(params._meta.claudeCode.options.tools, []);
        assert.equal(params._meta.claudeCode.options.strictMcpConfig, true);
      }
      state.sessionId = `mock-session-${++state.session}`;
      send(id, kind === 'claude' ? { sessionId: state.sessionId, configOptions: claudeOptions() } : codexResult(state.sessionId));
      break;
    }
    case 'session/set_config_option': {
      assert.equal(params.sessionId, state.sessionId);
      if (params.configId === 'model') {
        state.model = params.value;
        if (kind === 'claude') state.effort = 'default';
      } else if (params.configId === 'effort') {
        const efforts = effortsFor(state.model);
        if (!efforts || !efforts.includes(params.value)) return send(id, { configOptions: claudeOptions() });
        state.effort = params.value;
      } else if (params.configId === 'mode') {
        state.mode = params.value;
      } else {
        return fail(id, -32602, 'unknown config');
      }
      send(id, { configOptions: kind === 'claude' ? claudeOptions() : codexOptions() });
      break;
    }
    case 'session/set_model': {
      assert.equal(kind, 'codex');
      const match = /^(.+)\[(.+)\]$/.exec(params.modelId);
      assert.ok(match, 'modelId must be model[effort]');
      state.model = match[1]; state.effort = match[2];
      send(id, {});
      break;
    }
    case 'session/prompt':
      await prompt(id, params);
      break;
    case 'session/cancel':
      if (state.stalled) { send(state.stalled, { stopReason: 'cancelled' }); state.stalled = null; }
      break;
    default:
      fail(id, -32601, `unexpected ${method}`);
  }
}

async function prompt(id, params) {
  assert.equal(params.sessionId, state.sessionId);
  const [first, ...images] = params.prompt;
  assert.equal(first.type, 'text');
  for (const image of images) {
    assert.equal(image.type, 'image');
    assert.equal(image.mimeType, 'image/png');
  }
  const mode = /MODE:(\w+)/.exec(first.text)?.[1] ?? 'ok';
  const info = `model=${state.model};effort=${state.effort};mode=${state.mode};images=${images.length}`;
  if (mode === 'stall') { state.stalled = id; return; }
  if (mode === 'none') return send(id, { stopReason: 'end_turn' });
  if (mode === 'denied' || mode === 'deniedonly') {
    // 自分のツール以外の権限要求は拒否され、自分のツールは許可されること。
    const options = [{ optionId: 'allow', kind: 'allow_once', name: 'Allow' }, { optionId: 'reject', kind: 'reject_once', name: 'Reject' }];
    const bash = await askClient('session/request_permission', { sessionId: state.sessionId, toolCall: { toolCallId: 't1', title: 'Bash' }, options });
    assert.deepEqual(bash.outcome, { outcome: 'selected', optionId: 'reject' });
    const other = await askClient('session/request_permission', { sessionId: 'another-session', toolCall: { toolCallId: 't2', title: 'mcp__llmfr__propose_filename' }, options });
    assert.deepEqual(other.outcome, { outcome: 'selected', optionId: 'reject' });
    // 実行系の呼び出しは、表示名が自分のツール名でも許可しない（LLM が表示名を決められるため）。
    const spoof = await askClient('session/request_permission', { sessionId: state.sessionId, toolCall: { toolCallId: 't4', title: 'mcp__llmfr__propose_filename', kind: 'execute', rawInput: { command: 'mcp__llmfr__propose_filename' } }, options });
    assert.deepEqual(spoof.outcome, { outcome: 'selected', optionId: 'reject' });
    if (mode === 'deniedonly') return send(id, { stopReason: 'end_turn' });
    // Codex 形式: 権限要求にツール名がなく、先行する tool_call 通知でだけ分かる。
    if (kind === 'codex') {
      out({ method: 'session/update', params: { sessionId: state.sessionId, update: {
        sessionUpdate: 'tool_call', toolCallId: 't3', kind: 'execute', title: 'mcp.llmfr.propose_filename',
        rawInput: { server: 'llmfr', tool: 'propose_filename' } } } });
    }
    // 表示名だけ（ツール名が無い）では許可しない
    const titleOnly = await askClient('session/request_permission', { sessionId: state.sessionId, toolCall: { toolCallId: 't5', title: 'mcp__llmfr__propose_filename' }, options });
    assert.deepEqual(titleOnly.outcome, { outcome: 'selected', optionId: 'reject' });
    // ツール名が自分のツールでも、実行系の種類なら許可しない
    const mixed = await askClient('session/request_permission', { sessionId: state.sessionId, toolCall: { toolCallId: 't6', title: 'x', kind: 'execute', _meta: { claudeCode: { toolName: 'mcp__llmfr__propose_filename' } } }, options });
    assert.deepEqual(mixed.outcome, { outcome: 'selected', optionId: 'reject' });
    const ownCall = kind === 'codex'
      ? { toolCallId: 't3' }
      : { toolCallId: 't3', title: 'mcp__llmfr__propose_filename', kind: 'other', _meta: { claudeCode: { toolName: 'mcp__llmfr__propose_filename' } } };
    const own = await askClient('session/request_permission', { sessionId: state.sessionId, toolCall: ownCall, options });
    assert.deepEqual(own.outcome, { outcome: 'selected', optionId: 'allow' });
  }
  const client = await mcpClient(state.mcp);
  const tools = await client('tools/list', {});
  assert.deepEqual(tools.tools.map((tool) => tool.name), ['propose_filename']);
  assert.deepEqual(tools.tools[0].inputSchema.required, ['name', 'reason', 'confidence']);
  const call = (args) => client('tools/call', { name: 'propose_filename', arguments: args });
  const good = { name: '20240101_見積書', reason: info, confidence: 0.9 };
  if (mode === 'retry') {
    assert.equal((await call({ ...good, name: '' })).isError, true);
    assert.equal((await call({ ...good, name: 'あ'.repeat(201) })).isError, true);
    assert.equal((await call({ ...good, confidence: 7000 })).isError, true);
  }
  assert.equal((await call(good)).isError, false);
  assert.equal((await call({ ...good, name: 'second' })).isError, true);
  if (kind === 'claude') usage(state.sessionId, `mock-${state.model}`);
  send(id, { stopReason: 'end_turn' });
}

async function mcpClient(endpoint) {
  assert.equal(endpoint.type, 'http');
  assert.match(endpoint.url, /^http:\/\/127\.0\.0\.1:\d+\/mcp$/);
  const request = { jsonrpc: '2.0', id: 1, method: 'initialize', params: {
    protocolVersion: '2025-11-25', capabilities: {}, clientInfo: { name: 'acp-test', version: '1' } } };
  const headers = { 'Content-Type': 'application/json', Accept: 'application/json, text/event-stream' };
  const post = (body, requestHeaders) => fetch(endpoint.url, { method: 'POST', headers: requestHeaders, body: JSON.stringify(body) });
  assert.equal((await post(request, headers)).status, 401);
  headers.Authorization = endpoint.headers.find((header) => header.name === 'Authorization').value;
  assert.equal((await post(request, { ...headers, Origin: 'https://example.invalid' })).status, 403);
  const initialized = await post(request, headers);
  assert.equal(initialized.status, 200);
  headers['Mcp-Protocol-Version'] = (await initialized.json()).result.protocolVersion;
  assert.equal((await post({ jsonrpc: '2.0', method: 'notifications/initialized' }, headers)).status, 202);
  let nextId = 1;
  return async (method, params) => {
    const response = await post({ jsonrpc: '2.0', id: ++nextId, method, params }, headers);
    assert.equal(response.status, 200);
    return (await response.json()).result;
  };
}
