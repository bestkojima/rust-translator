export type Mode = 'translate' | 'explain';
export type GatewayConnection = {
  id: string;
  name: string;
  base_url: string;
  has_key?: boolean;
  credential_error?: string | null;
};
export type GatewayRoute = { connection_id: string; model: string };
export type GatewayConfig = {
  connections: GatewayConnection[];
  chat_primary: GatewayRoute | null;
  chat_backup: GatewayRoute | null;
  search_primary: GatewayRoute | null;
  search_backup: GatewayRoute | null;
  mode: Mode;
};
type GatewayModel = { id: string; name: string; supports_tool_call?: boolean };
type RouteName = 'chat_primary' | 'chat_backup' | 'search_primary' | 'search_backup';
type GatewayCall = <T>(command: string, args?: Record<string, unknown>) => Promise<T>;
const routeNames: RouteName[] = ['chat_primary', 'chat_backup', 'search_primary', 'search_backup'];
const escapeHtml = (value: unknown) => String(value).replace(/[&<>"']/g, character => ({
  '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#039;',
}[character]!));
const describeError = (error: unknown) => error instanceof Error ? error.message : String(error);

export function emptyGatewayConfig(): GatewayConfig {
  return { connections: [], chat_primary: null, chat_backup: null, search_primary: null, search_backup: null, mode: 'translate' };
}

// This page keeps only non-secret drafts. API keys stay in their password input
// until the native command saves them, and are excluded from the main snapshot.
export class GatewaySettings {
  private config = emptyGatewayConfig();
  private routes = emptyGatewayConfig();
  private connection = { id: '', name: '', base_url: '' };
  private selectedId: string | null = null;
  private models: Record<string, GatewayModel[]> = {};
  private loading = false;
  private busy = false;
  private error = '';
  private message = '';
  private messageError = false;
  private messageScope: 'connection' | 'routes' = 'connection';
  private generation = 0;

  constructor(
    private call: GatewayCall,
    private update: () => void,
    private notify: (message: string, kind?: 'success' | 'error') => void,
  ) {}

  get selectedConnectionId() {
    return this.selectedId;
  }

  async open(selectedId?: string | null) {
    const generation = ++this.generation;
    this.loading = true;
    this.error = '';
    this.message = '';
    this.update();
    try {
      const config = await this.call<GatewayConfig>('get_gateway_config');
      if (generation !== this.generation) return;
      this.config = config;
      this.routes = structuredClone(config);
      const selected = selectedId === undefined
        ? config.connections[0]
        : config.connections.find(connection => connection.id === selectedId);
      this.selectConnection(selected?.id || null);
    } catch (error) {
      if (generation !== this.generation) return;
      this.config = emptyGatewayConfig();
      this.routes = emptyGatewayConfig();
      this.selectConnection(null);
      this.error = describeError(error);
    } finally {
      if (generation === this.generation) {
        this.loading = false;
        this.update();
      }
    }
  }

  private selectConnection(connectionId: string | null) {
    this.selectedId = connectionId;
    const connection = this.config.connections.find(connection => connection.id === connectionId);
    this.connection = connection
      ? { id: connection.id, name: connection.name, base_url: connection.base_url }
      : { id: crypto.randomUUID(), name: '', base_url: '' };
    this.message = '';
  }

  input(element: HTMLInputElement | HTMLSelectElement | HTMLTextAreaElement) {
    if (element.id === 'gateway-name') this.connection.name = element.value;
    if (element.id === 'gateway-address') this.connection.base_url = element.value;
    for (const routeName of routeNames) {
      if (element.id === `${routeName}-connection`) {
        const previous = this.routes[routeName];
        this.routes[routeName] = element.value ? { connection_id: element.value, model: previous?.model || '' } : null;
        const modelInput = document.getElementById(`${routeName}-model`) as HTMLInputElement | null;
        if (modelInput) {
          modelInput.disabled = !element.value;
          modelInput.setAttribute('list', `gateway-models-${element.value}`);
          if (!element.value) modelInput.value = '';
        }
      }
      if (element.id === `${routeName}-model` && this.routes[routeName]) {
        this.routes[routeName]!.model = element.value;
      }
    }
  }

  private routeFields(routeName: RouteName, label: string, backup = false) {
    const route = this.routes[routeName];
    const options = this.config.connections.map(connection => `
      <option value="${escapeHtml(connection.id)}" ${route?.connection_id === connection.id ? 'selected' : ''}>${escapeHtml(connection.name)}</option>`).join('');
    return `<div class="gateway-route">
      <h3>${label}</h3>
      <label class="input-label" for="${routeName}-connection">接入点</label>
      <select id="${routeName}-connection">
        <option value="">${backup ? '不使用备用' : '未配置'}</option>${options}
      </select>
      <label class="input-label" for="${routeName}-model">模型 ID</label>
      <input id="${routeName}-model" list="gateway-models-${escapeHtml(route?.connection_id || '')}" value="${escapeHtml(route?.model || '')}"
        placeholder="${routeName === 'chat_primary' ? 'cn:deepseek-v4.1-flash' : '输入或选择模型 ID'}" autocomplete="off" spellcheck="false" ${route ? '' : 'disabled'}>
    </div>`;
  }

  private status(scope: 'connection' | 'routes') {
    return `<p id="gateway-${scope}-status" class="gateway-status ${this.messageError ? 'error' : ''}" role="status" aria-live="polite">${this.messageScope === scope ? escapeHtml(this.message) : ''}</p>`;
  }
  render() {
    const back = '<button class="text-link back-link" data-action="provider-list">← 返回模型接口</button>';
    const heading = `<div class="page-head"><div><h1>自定义<span>网关。</span></h1><p class="lead">为名词解释配置聊天模型与搜索工具，翻译服务保持独立。</p></div></div>`;
    if (this.loading) return `${back}${heading}<p role="status">正在读取网关配置…</p>`;
    const current = this.config.connections.find(connection => connection.id === this.selectedId);
    const keyStatus = current?.credential_error || (current?.has_key ? '密钥已保存在 Windows 凭据管理器中。' : '尚未保存密钥。');
    const connections = this.config.connections.map(connection => `<button class="gateway-connection ${connection.id === this.selectedId ? 'selected' : ''}"
      data-action="gateway-select" data-connection-id="${escapeHtml(connection.id)}" aria-pressed="${connection.id === this.selectedId}">
      <strong>${escapeHtml(connection.name)}</strong><span>${escapeHtml(connection.base_url)}</span>
      <small>${connection.credential_error ? '凭据读取失败' : connection.has_key ? '已保存密钥' : '未保存密钥'}</small></button>`).join('');
    const modelLists = Object.entries(this.models).map(([connectionId, models]) => {
      const modelOptions = models.map(model => {
        let toolCapabilityLabel = '';
        if (model.supports_tool_call === true) {
          toolCapabilityLabel = ' · 支持工具调用';
        } else if (model.supports_tool_call === false) {
          toolCapabilityLabel = ' · 不支持工具调用';
        }
        const modelLabel = `${model.name}${toolCapabilityLabel}`;
        return `<option value="${escapeHtml(model.id)}" label="${escapeHtml(modelLabel)}"></option>`;
      }).join('');
      return `<datalist id="gateway-models-${escapeHtml(connectionId)}">${modelOptions}</datalist>`;
    }).join('');
    return `${back}${heading}
      ${this.error ? `<p class="error" role="alert">${escapeHtml(this.error)}。可重新填写并保存，普通翻译不受影响。</p>` : ''}
      <fieldset class="gateway-form" ${this.busy ? 'disabled' : ''}>
        <section class="gateway-section" aria-labelledby="gateway-connections-title">
          <div class="gateway-section-heading"><h2 id="gateway-connections-title">接入点</h2><button class="button secondary" data-action="gateway-new">添加接入点</button></div>
          ${connections ? `<div class="gateway-connections">${connections}</div>` : '<p class="muted">先添加一个网关接入点，再为聊天和搜索选择路由。</p>'}
          <div class="gateway-editor">
            <h3>${current ? '编辑接入点' : '新接入点'}</h3>
            <label class="input-label" for="gateway-name">名称</label>
            <input id="gateway-name" value="${escapeHtml(this.connection.name)}" maxlength="80" placeholder="例如：常用网关" autocomplete="off">
            <label class="input-label" for="gateway-address">网关地址</label>
            <input id="gateway-address" type="url" value="${escapeHtml(this.connection.base_url)}" placeholder="https://gateway.example" autocomplete="off" spellcheck="false" aria-describedby="gateway-address-help">
            <p class="muted small" id="gateway-address-help">可填写根地址或 /v1 地址，自定义路径会保留。更改地址会清除旧密钥。</p>
            <div class="gateway-actions"><button class="button primary" data-action="gateway-save-connection">保存接入点</button>${current ? '<button class="text-link gateway-delete" data-action="gateway-delete">删除接入点</button>' : ''}</div>
            ${current ? `<div class="gateway-credentials">
              <label class="input-label" for="gateway-api-key">API Key</label>
              <div class="key-row"><div class="key-input-wrap"><input id="gateway-api-key" type="password" placeholder="${current.has_key ? '已保存，输入新密钥可替换' : '粘贴此接入点的 API Key'}" autocomplete="new-password" spellcheck="false"></div><button class="button primary" data-action="gateway-save-key">保存密钥</button>${current.has_key ? '<button class="button secondary" data-action="gateway-clear-key">清除</button>' : ''}</div>
              <p class="small ${current.credential_error ? 'error' : 'muted'}">${escapeHtml(keyStatus)}聊天和搜索可复用此接入点的一把密钥。</p>
              <button class="button secondary" data-action="gateway-models" ${current.has_key ? '' : 'disabled'}>获取模型列表</button>
            </div>` : '<p class="muted small">保存接入点后可设置密钥和获取模型列表。</p>'}
            ${this.status('connection')}
          </div>
        </section>
        <section class="gateway-section" aria-labelledby="gateway-routes-title">
          <div class="gateway-section-heading"><h2 id="gateway-routes-title">主用与备用</h2></div>
          <p class="muted">聊天与搜索分别切换备用。搜索模型需要网关支持搜索接口；模型列表未标注工具能力时，请向网关确认。</p>
          <div class="gateway-route-columns"><div><h2 class="gateway-route-title">聊天模型</h2>${this.routeFields('chat_primary', '主用聊天')}${this.routeFields('chat_backup', '备用聊天', true)}</div>
            <div><h2 class="gateway-route-title">搜索工具</h2>${this.routeFields('search_primary', '主用搜索')}${this.routeFields('search_backup', '备用搜索', true)}</div></div>
          <button class="button primary" data-action="gateway-save-routes">保存路由</button>
          ${this.status('routes')}
          ${modelLists}
        </section>
      </fieldset>`;
  }

  async action(action: string, button: HTMLButtonElement) {
    if (this.busy) return;
    if (action === 'gateway-new' || action === 'gateway-select') {
      this.selectConnection(action === 'gateway-new' ? null : button.dataset.connectionId || null);
      this.update();
      return;
    }
    if (action === 'gateway-delete' && !window.confirm('删除此接入点？它的密钥和相关路由也会被清除。')) return;
    const keyInput = document.getElementById('gateway-api-key') as HTMLInputElement | null;
    const apiKey = action === 'gateway-save-key' ? keyInput?.value.trim() || '' : '';
    if (action === 'gateway-save-key' && !apiKey) {
      keyInput?.focus();
      this.notify('请先输入 API Key', 'error');
      return;
    }
    this.busy = true;
    button.disabled = true;
    const fieldset = document.querySelector<HTMLFieldSetElement>('.gateway-form');
    if (fieldset) fieldset.disabled = true;
    this.messageError = false;
    this.messageScope = action === 'gateway-save-routes' ? 'routes' : 'connection';
    this.message = action === 'gateway-models' ? '正在获取模型列表…' : action === 'gateway-delete' ? '正在删除接入点…' : '正在保存…';
    for (const scope of ['connection', 'routes']) {
      const status = document.getElementById(`gateway-${scope}-status`);
      if (status) {
        status.textContent = scope === this.messageScope ? this.message : '';
        status.classList.remove('error');
      }
    }
    const generation = this.generation;
    try {
      if (action === 'gateway-save-connection') {
        const updated = structuredClone(this.config);
        const index = updated.connections.findIndex(connection => connection.id === this.connection.id);
        if (index >= 0) updated.connections[index] = { ...this.connection };
        else updated.connections.push({ ...this.connection });
        const saved = await this.call<GatewayConfig>('save_gateway_config', { config: updated });
        if (generation !== this.generation) return;
        const oldConnection = this.config.connections.find(connection => connection.id === this.connection.id);
        const addressChanged = oldConnection && saved.connections.find(connection => connection.id === oldConnection.id)?.base_url !== oldConnection.base_url;
        this.config = saved;
        this.selectedId = this.connection.id;
        const connection = saved.connections.find(connection => connection.id === this.selectedId)!;
        this.connection = { id: connection.id, name: connection.name, base_url: connection.base_url };
        if (addressChanged) delete this.models[connection.id];
        this.error = '';
        this.message = addressChanged ? '地址已更新，请为新地址重新保存密钥。' : '接入点已保存。';
      } else if (action === 'gateway-delete' && this.selectedId) {
        const updated = structuredClone(this.config);
        updated.connections = updated.connections.filter(connection => connection.id !== this.selectedId);
        for (const routeName of routeNames) {
          if (updated[routeName]?.connection_id === this.selectedId) updated[routeName] = null;
          if (this.routes[routeName]?.connection_id === this.selectedId) this.routes[routeName] = null;
        }
        const saved = await this.call<GatewayConfig>('save_gateway_config', { config: updated });
        if (generation !== this.generation) return;
        this.config = saved;
        delete this.models[this.selectedId];
        this.selectConnection(this.config.connections[0]?.id || null);
        this.message = '接入点、密钥及相关路由已清除。';
      } else if (action === 'gateway-save-routes') {
        const updated = structuredClone(this.config);
        for (const routeName of routeNames) updated[routeName] = this.routes[routeName];
        const saved = await this.call<GatewayConfig>('save_gateway_config', { config: updated });
        if (generation !== this.generation) return;
        this.config = saved;
        this.routes = structuredClone(this.config);
        this.message = '聊天与搜索路由已保存。';
      } else if (this.selectedId && action === 'gateway-models') {
        const models = await this.call<GatewayModel[]>('fetch_gateway_models', { connectionId: this.selectedId });
        if (generation !== this.generation) return;
        this.models[this.selectedId] = models;
        this.message = models.length ? `已获取 ${models.length} 个模型，可在路由中选择或手动填写模型 ID。` : '网关返回空模型列表，仍可手动填写模型 ID。';
      } else if (this.selectedId && (action === 'gateway-save-key' || action === 'gateway-clear-key')) {
        await this.call(action === 'gateway-save-key' ? 'set_gateway_key' : 'clear_gateway_key', {
          connectionId: this.selectedId,
          ...(action === 'gateway-save-key' ? { apiKey } : {}),
        });
        if (keyInput) keyInput.value = '';
        if (generation !== this.generation) return;
        delete this.models[this.selectedId];
        const refreshed = await this.call<GatewayConfig>('get_gateway_config');
        if (generation !== this.generation) return;
        this.config = refreshed;
        this.message = action === 'gateway-save-key' ? '密钥已保存。' : '密钥已清除。';
      }
    } catch (error) {
      if (generation !== this.generation) return;
      this.message = describeError(error);
      this.messageError = true;
    } finally {
      this.busy = false;
      this.update();
    }
  }
}
