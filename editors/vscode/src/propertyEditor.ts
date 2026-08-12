import * as vscode from 'vscode';
import * as fs from 'fs';
import * as path from 'path';
import { RovueCli } from './cli';
import { MetaResponse, RovueNode, SchemaResponse, toWebviewNode } from './model';
import { RovueExplorer } from './explorer';
import { isOpenableComponent } from './logic';
import { normalizeColorHex } from './color';

export class RovuePropertyEditor implements vscode.WebviewViewProvider {
  private view?: vscode.WebviewView;
  private node?: RovueNode;
  private instancePick?: { node: RovueNode; key: string };
  private propertyUpdateQueue: Promise<void> = Promise.resolve();

  public constructor(private readonly cli: RovueCli, private readonly explorer: RovueExplorer) {}

  public resolveWebviewView(view: vscode.WebviewView): void {
    this.view = view;
    view.webview.options = { enableScripts: true };
    view.webview.html = this.html();
    view.webview.onDidReceiveMessage(async (message: { type: string; key?: string; value?: unknown; file?: string }) => {
      if (message.type === 'ready') await this.render();
      if (message.type === 'pickInstance' && this.node && message.key) {
        if (message.key === 'Parent') {
          this.explorer.startParentPick(this.node);
        } else {
          this.startInstancePropertyPick(message.key);
        }
        return;
      }
      if (message.type === 'cancelInstancePick') {
        this.cancelInstancePick();
        await this.render();
        return;
      }
      if (message.type === 'openComponent' && this.node && typeof message.file === 'string' && isOpenableComponent(message.file)) {
        const filePath = path.join(this.explorer.fsPath(this.node), message.file);
        if (fs.existsSync(filePath)) {
          await vscode.commands.executeCommand('vscode.open', vscode.Uri.file(filePath));
        }
      }
      if (message.type === 'set' && message.key && this.node) {
        await this.updateProperty(this.node, message.key, serializeValue(message.value));
      }
    });
    void this.render();
  }

  public setNode(node?: RovueNode): void {
    this.node = node;
    void this.render();
  }

  public refresh(): void {
    void this.render();
  }

  public startInstancePropertyPick(key: string): void {
    if (!this.node) return;
    this.instancePick = { node: this.node, key };
    void vscode.window.showInformationMessage(`Select an instance for ${key} in the Rovue Explorer.`);
  }

  public isPickingInstance(): boolean {
    return this.instancePick !== undefined;
  }

  public cancelInstancePick(): void {
    this.instancePick = undefined;
    this.explorer.cancelParentPick();
  }

  public async applyPickedInstance(target: RovueNode): Promise<boolean> {
    const pick = this.instancePick;
    this.instancePick = undefined;
    if (!pick) return false;

    await this.updateProperty(pick.node, pick.key, this.explorer.workspaceRelativePath(target));
    return true;
  }

  private async updateProperty(node: RovueNode, key: string, value: string): Promise<void> {
    this.propertyUpdateQueue = this.propertyUpdateQueue
      .catch(() => undefined)
      .then(async () => {
        await this.cli.runJson(['set', this.explorer.fsPath(node), `--${key}`, value]);
        if (this.node === node) await this.render();
      })
      .catch((error) => {
        void vscode.window.showErrorMessage(`Rovue: ${error instanceof Error ? error.message : String(error)}`);
      });
    await this.propertyUpdateQueue;
  }

  private async render(): Promise<void> {
    if (!this.view) return;
    if (!this.node) {
      await this.view.webview.postMessage({ type: 'empty' });
      return;
    }

    try {
      const nodePath = this.explorer.fsPath(this.node);
      const schema = await this.cli.runJson<SchemaResponse>(['get', nodePath, '--schema']);
      const meta = await this.cli.runJson<MetaResponse>(['get', nodePath, '--all']);
      const components = ['meta.yaml', 'init.luau']
        .filter((fileName) => fs.existsSync(path.join(nodePath, fileName)));
      await this.view.webview.postMessage({ type: 'data', node: toWebviewNode(this.node), schema, meta, components });
    } catch (error) {
      await this.view.webview.postMessage({ type: 'error', message: error instanceof Error ? error.message : String(error) });
    }
  }

  private html(): string {
    return `<!doctype html>
<html><head><meta charset="UTF-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<style>
:root{color-scheme:light dark}*{box-sizing:border-box}body{font-family:var(--vscode-font-family);font-size:12px;color:var(--vscode-foreground);background:var(--vscode-sideBar-background);padding:8px;margin:0}.header{display:flex;align-items:center;gap:8px;padding:4px 2px 10px;border-bottom:1px solid var(--vscode-panel-border)}.name{flex:1;min-width:0;font-weight:600;font-size:13px;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}.component-picker{position:relative;margin-left:auto}.parent-picker{cursor:pointer;text-align:left}.parent-picker.picking{color:var(--vscode-textLink-foreground)}.component-trigger{display:inline-flex;align-items:center;max-width:125px;overflow:hidden;text-overflow:ellipsis;white-space:nowrap;color:var(--vscode-descriptionForeground);background:color-mix(in srgb,var(--vscode-panel-border) 35%,transparent);border:1px solid var(--vscode-panel-border);border-radius:3px;padding:1px 5px;cursor:pointer;font:inherit;font-size:11px;line-height:1.2;transition:background .12s ease,border-color .12s ease}.component-trigger:hover{background:var(--vscode-list-hoverBackground);border-color:var(--vscode-descriptionForeground)}.component-trigger:focus-visible{outline:1px solid var(--vscode-focusBorder);outline-offset:2px}.component-menu{position:absolute;z-index:10;right:0;top:calc(100% + 4px);min-width:130px;padding:3px;background:var(--vscode-quickInput-background,var(--vscode-editorWidget-background));border:1px solid var(--vscode-widget-border,var(--vscode-panel-border));border-radius:4px;box-shadow:0 4px 12px rgba(0,0,0,.35)}.component-menu[hidden]{display:none}.component-item{display:flex;align-items:center;gap:7px;width:100%;padding:5px 7px;color:var(--vscode-quickInput-foreground,var(--vscode-foreground));background:transparent;border:0;border-radius:2px;text-align:left;font:inherit;cursor:pointer}.component-item:hover,.component-item:focus-visible{background:var(--vscode-list-hoverBackground);outline:none}.file-icon{position:relative;width:12px;height:14px;flex:0 0 12px;border:1px solid var(--vscode-descriptionForeground);border-radius:1px;opacity:.9}.file-icon::before{content:'';position:absolute;right:-1px;top:-1px;width:4px;height:4px;background:var(--vscode-quickInput-background,var(--vscode-editorWidget-background));border-left:1px solid var(--vscode-descriptionForeground);border-bottom:1px solid var(--vscode-descriptionForeground)}.file-icon::after{position:absolute;left:2px;bottom:1px;font-size:7px;line-height:7px;font-weight:700;color:var(--vscode-descriptionForeground)}.meta-icon::after{content:'Y'}.script-icon{border-color:var(--vscode-textLink-foreground)}.script-icon::after{content:'λ';color:var(--vscode-textLink-foreground)}.group{margin-top:8px;border:1px solid var(--vscode-panel-border);border-radius:4px;overflow:hidden;background:var(--vscode-editor-background)}.group h3{font-size:11px;text-transform:uppercase;letter-spacing:.04em;padding:6px 8px;margin:0;background:var(--vscode-sideBarSectionHeader-background);color:var(--vscode-descriptionForeground);line-height:1.2}.row{display:grid;grid-template-columns:minmax(90px,1fr) minmax(100px,1.2fr);gap:8px;align-items:center;padding:5px 8px;border-top:1px solid color-mix(in srgb,var(--vscode-panel-border) 55%,transparent)}.label{overflow:hidden;text-overflow:ellipsis;white-space:nowrap}.input,select{width:100%;font:inherit;color:var(--vscode-input-foreground);background:var(--vscode-input-background);border:1px solid var(--vscode-input-border);border-radius:3px;padding:3px 5px}.input:disabled{opacity:.55}.color-control{display:flex;align-items:center;gap:5px;min-width:0}.color-swatch{display:block;width:23px;height:23px;flex:0 0 23px;padding:0;border:1px solid var(--vscode-input-border);border-radius:4px;overflow:hidden;background:var(--vscode-input-background);cursor:pointer}.color-swatch:hover{border-color:var(--vscode-focusBorder)}.color-swatch input{display:block;width:100%;height:100%;min-width:100%;min-height:100%;margin:0;padding:0;border:0;border-radius:0;appearance:none;-webkit-appearance:none;background:transparent;cursor:pointer}.color-swatch input::-webkit-color-swatch-wrapper{padding:0}.color-swatch input::-webkit-color-swatch{border:0;border-radius:0}.color-swatch input::-moz-color-swatch{border:0;border-radius:0}.color-hex{min-width:0}.color-hex.invalid{border-color:var(--vscode-errorForeground)}.empty{padding:18px 8px;color:var(--vscode-descriptionForeground);text-align:center}.error{padding:8px;color:var(--vscode-errorForeground)}
</style></head><body><div id="app"><div class="empty">Select an instance in the Rovue Explorer.</div></div>
<script>
const vscode=acquireVsCodeApi(); const app=document.getElementById('app'); let activePicker=null; let activeMenu=null; let activeTrigger=null; function closeComponentPicker(){if(activeMenu){activeMenu.hidden=true;}if(activeTrigger){activeTrigger.setAttribute('aria-expanded','false');}} document.addEventListener('pointerdown',event=>{if(activePicker && event.target instanceof Node && !activePicker.contains(event.target))closeComponentPicker();},true); document.addEventListener('keydown',event=>{if(event.key==='Escape'){closeComponentPicker();vscode.postMessage({type:'cancelInstancePick'});if(activeTrigger)activeTrigger.focus();}});
window.addEventListener('message',event=>{const m=event.data;if(m.type==='empty')empty();if(m.type==='error')error(m.message);if(m.type==='data')render(m);});
function empty(){app.innerHTML='<div class="empty">Select an instance in the Rovue Explorer.</div>';}
function error(message){app.innerHTML='<div class="error">'+escapeHtml(message)+'</div>';}
function render(m){const schema=m.schema||{};const properties=schema.Properties||{};const saved=(m.meta&&m.meta.Properties)||{};app.innerHTML='';const head=document.createElement('div');head.className='header';const name=document.createElement('span');name.className='name';name.textContent=m.node.name;head.appendChild(name);const picker=document.createElement('div');picker.className='component-picker';activePicker=picker;const trigger=document.createElement('button');trigger.type='button';trigger.className='component-trigger';trigger.textContent=m.node.className;trigger.title='Show instance files';trigger.setAttribute('aria-haspopup','true');trigger.setAttribute('aria-expanded','false');activeTrigger=trigger;const menu=document.createElement('div');menu.className='component-menu';menu.hidden=true;activeMenu=menu;const files=Array.isArray(m.components)?m.components:[];for(const fileName of files){const item=document.createElement('button');item.type='button';item.className='component-item';item.dataset.file=fileName;item.setAttribute('aria-label','Open '+fileName);const icon=document.createElement('span');icon.className='file-icon '+(fileName==='meta.yaml'?'meta-icon':'script-icon');icon.setAttribute('aria-hidden','true');const label=document.createElement('span');label.textContent=fileName;item.appendChild(icon);item.appendChild(label);item.onclick=()=>{vscode.postMessage({type:'openComponent',file:fileName});menu.hidden=true;trigger.setAttribute('aria-expanded','false');};menu.appendChild(item);}trigger.onclick=()=>{menu.hidden=!menu.hidden;trigger.setAttribute('aria-expanded',String(!menu.hidden));if(!menu.hidden){const first=menu.querySelector('.component-item');if(first)first.focus();}};picker.appendChild(trigger);picker.appendChild(menu);head.appendChild(picker);app.appendChild(head);const groups=new Map();for(const [key,desc] of Object.entries(properties)){const category=desc.category||'Data';if(!groups.has(category))groups.set(category,[]);groups.get(category).push([key,desc]);}for(const [category,items] of groups){const section=document.createElement('section');section.className='group';const title=document.createElement('h3');title.textContent=category;const body=document.createElement('div');body.className='group-body';section.appendChild(title);section.appendChild(body);for(const [key,desc] of items){const row=document.createElement('div');row.className='row';const label=document.createElement('label');label.className='label';label.title=key;label.textContent=key;const fieldControl=control(key,desc,saved[key]!==undefined?saved[key]:desc.value,m.node.parentName);row.appendChild(label);row.appendChild(fieldControl);body.appendChild(row);}app.appendChild(section);}}
function control(key,desc,value,parentName){const type=desc.type||'string';if(key==='Parent'||type==='Instance'){return instanceControl(key,value,parentName);}if(desc.locked||desc.editable===false||key==='ClassName'){return readOnlyControl(value,desc.readOnlyReason||'Read-only property');}if(type==='boolean'){const input=document.createElement('input');input.type='checkbox';input.checked=value===true||value==='true';input.onchange=()=>send(key,input.checked);return input;}if(type==='Color3'||type==='Color3uint8'){return colorControl(key,value);}if(type==='Enum'){return enumControl(key,desc,value);}const input=document.createElement('input');input.className='input';input.type='text';input.value=display(value);input.title=desc.editor==='unsupported'?'Unsupported structured type; value is preserved as text':'Edit '+type;input.onchange=()=>send(key,input.value.trim());return input;}
function instanceDisplay(value){const text=display(value).replace(/[\\/]$/,'');if(!text)return '';const parts=text.split(/[\\/]/);return parts[parts.length-1]||text;}
function instanceControl(key,value,parentName){const button=document.createElement('button');button.type='button';button.className='input parent-picker';const isParent=key==='Parent';button.textContent=isParent?(parentName||'Workspace'):(instanceDisplay(value)||'Select Instance…');button.title=isParent?'Select a new parent in the Rovue Explorer':'Select an instance in the Rovue Explorer';button.onclick=()=>{button.classList.add('picking');button.textContent='Select in Explorer…';vscode.postMessage({type:'pickInstance',key});};return button;}
function readOnlyControl(value,reason){const input=document.createElement('input');input.className='input';input.value=display(value);input.disabled=true;input.title=reason;return input;}
function enumControl(key,desc,value){const select=document.createElement('select');const options=Array.isArray(desc.options)?desc.options:[];for(const optionValue of options.length?options:[value]){const option=document.createElement('option');option.textContent=optionValue;option.value=optionValue;option.selected=String(optionValue)===String(value);select.appendChild(option);}select.onchange=()=>send(key,select.value);return select;}
function colorControl(key,value){const normalized=normalizeColor(value)||'#FFFFFF';const wrapper=document.createElement('div');wrapper.className='color-control';const swatch=document.createElement('span');swatch.className='color-swatch';const picker=document.createElement('input');picker.type='color';picker.value=normalized;picker.title='Choose a color';const hex=document.createElement('input');hex.className='input color-hex';hex.type='text';hex.value=normalized;hex.maxLength=7;hex.placeholder='#RRGGBB';hex.setAttribute('aria-label',key+' hex color');function update(next,commit){const parsed=normalizeColor(next);if(!parsed){hex.classList.add('invalid');return;}hex.classList.remove('invalid');picker.value=parsed;hex.value=parsed;if(commit)send(key,parsed);}picker.onchange=()=>update(picker.value,true);hex.onchange=()=>update(hex.value,true);hex.onkeydown=event=>{if(event.key==='Enter'){event.preventDefault();update(hex.value,true);hex.blur();}};swatch.appendChild(picker);wrapper.appendChild(swatch);wrapper.appendChild(hex);return wrapper;}
const normalizeColor=${normalizeColorHex.toString()};function send(key,value){vscode.postMessage({type:'set',key,value});}
function display(value){if(value===undefined||value===null)return '';if(Array.isArray(value))return value.map(display).join(', ');if(typeof value==='object')return Object.values(value).map(display).join(', ');return String(value).replace(/[{}]/g,'');}
function escapeHtml(value){return String(value).replace(/[&<>\"]/g,c=>({'&':'&amp;','<':'&lt;','>':'&gt;','\\"':'&quot;'}[c]||c));}
vscode.postMessage({type:'ready'});
</script></body></html>`;
  }
}

function serializeValue(value: unknown): string {
  if (typeof value === 'string') return value;
  if (typeof value === 'boolean') return value ? 'true' : 'false';
  if (typeof value === 'number') return String(value);
  return JSON.stringify(value);
}
