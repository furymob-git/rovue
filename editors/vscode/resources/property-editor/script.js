const vscode = acquireVsCodeApi();
const app = document.getElementById('app');
let activePicker = null;
let activeMenu = null;
let activeTrigger = null;

function closeComponentPicker() {
  if (activeMenu) activeMenu.hidden = true;
  if (activeTrigger) activeTrigger.setAttribute('aria-expanded', 'false');
}

document.addEventListener('pointerdown', (event) => {
  if (activePicker && event.target instanceof Node && !activePicker.contains(event.target)) {
    closeComponentPicker();
  }
}, true);

document.addEventListener('keydown', (event) => {
  if (event.key === 'Escape') {
    closeComponentPicker();
    vscode.postMessage({ type: 'cancelInstancePick' });
    if (activeTrigger) activeTrigger.focus();
  }
});

window.addEventListener('message', (event) => {
  const m = event.data;
  if (m.type === 'empty') empty();
  if (m.type === 'error') error(m.message);
  if (m.type === 'data') render(m);
});

function empty() {
  app.innerHTML = '<div class="empty">Select an instance in the Rovue Explorer.</div>';
}

function error(message) {
  app.innerHTML = '<div class="error">' + escapeHtml(message) + '</div>';
}

function render(m) {
  const schema = m.schema || {};
  const properties = schema.Properties || {};
  const saved = (m.meta && m.meta.Properties) || {};
  const tags = (m.meta && m.meta.Tags) || [];
  const attributes = (m.meta && m.meta.Attributes) || {};
  app.innerHTML = '';

  const head = document.createElement('div');
  head.className = 'header';
  const name = document.createElement('span');
  name.className = 'name';
  name.textContent = m.node.name;
  head.appendChild(name);

  // Which catalogue decided these rows. A mismatch against the user's Studio
  // is otherwise indistinguishable from a Rovue bug, so the provenance is
  // always visible and never a modal.
  const provenance = typeof schema.Provenance === 'string' ? schema.Provenance : '';
  const studioVersion = typeof schema.StudioVersion === 'string' ? schema.StudioVersion : '';
  if (provenance || studioVersion) {
    const source = document.createElement('span');
    source.className = 'provenance';
    const parts = [];
    if (studioVersion) parts.push('Studio ' + studioVersion);
    if (provenance) parts.push(provenance);
    source.textContent = parts.join(' · ');
    source.title =
      'Property rows come from the ' +
      (provenance || 'bundled') +
      ' Studio catalogue' +
      (studioVersion ? ' captured from ' + studioVersion : '') +
      '. Set ROVUE_STUDIO_CATALOG to use a snapshot of your own Studio build.';
    head.appendChild(source);
  }

  const picker = document.createElement('div');
  picker.className = 'component-picker';
  activePicker = picker;

  const trigger = document.createElement('button');
  trigger.type = 'button';
  trigger.className = 'component-trigger';
  trigger.textContent = m.node.className;
  trigger.title = 'Show instance files';
  trigger.setAttribute('aria-haspopup', 'true');
  trigger.setAttribute('aria-expanded', 'false');
  activeTrigger = trigger;

  const menu = document.createElement('div');
  menu.className = 'component-menu';
  menu.hidden = true;
  activeMenu = menu;

  const files = Array.isArray(m.components) ? m.components : [];
  for (const fileName of files) {
    const item = document.createElement('button');
    item.type = 'button';
    item.className = 'component-item';
    item.dataset.file = fileName;
    item.setAttribute('aria-label', 'Open ' + fileName);
    const icon = document.createElement('span');
    icon.className = 'file-icon ' + (fileName === 'meta.yaml' ? 'meta-icon' : 'script-icon');
    icon.setAttribute('aria-hidden', 'true');
    const label = document.createElement('span');
    label.textContent = fileName;
    item.appendChild(icon);
    item.appendChild(label);
    item.onclick = () => {
      vscode.postMessage({ type: 'openComponent', file: fileName });
      menu.hidden = true;
      trigger.setAttribute('aria-expanded', 'false');
    };
    menu.appendChild(item);
  }

  trigger.onclick = () => {
    menu.hidden = !menu.hidden;
    trigger.setAttribute('aria-expanded', String(!menu.hidden));
    if (!menu.hidden) {
      const first = menu.querySelector('.component-item');
      if (first) first.focus();
    }
  };

  picker.appendChild(trigger);
  picker.appendChild(menu);
  head.appendChild(picker);
  app.appendChild(head);

  // Group properties in Studio's own order. The CLI emits `Sections` (category
  // rank, then name) and a global `order` per row, because JSON objects have no
  // insertion order — sorting here is what makes the panel match Studio's
  // General tab rather than falling back to alphabetical categories.
  const sections = Array.isArray(schema.Sections) ? schema.Sections : [];
  const rankOf = (name) => {
    const match = sections.find((entry) => entry.name === name);
    return match && typeof match.rank === 'number' ? match.rank : 7;
  };
  const groups = new Map();
  for (const [key, desc] of Object.entries(properties)) {
    const category = desc.category || 'Default';
    if (!groups.has(category)) groups.set(category, []);
    groups.get(category).push([key, desc]);
  }

  const orderedGroups = [...groups.entries()].sort((a, b) => {
    const rankDelta = rankOf(a[0]) - rankOf(b[0]);
    if (rankDelta !== 0) return rankDelta;
    return a[0] < b[0] ? -1 : a[0] > b[0] ? 1 : 0;
  });

  for (const [category, items] of orderedGroups) {
    const section = document.createElement('section');
    section.className = 'group';
    const title = document.createElement('h3');
    title.textContent = category;
    const body = document.createElement('div');
    body.className = 'group-body';
    section.appendChild(title);
    section.appendChild(body);

    items.sort((a, b) => {
      const orderA = typeof a[1].order === 'number' ? a[1].order : Number.MAX_SAFE_INTEGER;
      const orderB = typeof b[1].order === 'number' ? b[1].order : Number.MAX_SAFE_INTEGER;
      if (orderA !== orderB) return orderA - orderB;
      return a[0] < b[0] ? -1 : a[0] > b[0] ? 1 : 0;
    });

    for (const [key, desc] of items) {
      const row = document.createElement('div');
      row.className = 'row';
      const readOnly = desc.readOnly === true || desc.locked === true || desc.editable === false;
      if (readOnly) row.classList.add('readonly');
      const label = document.createElement('label');
      label.className = 'label';
      // The owning class is Studio's tooltip detail for inherited properties.
      label.title = desc.owner ? key + ' (' + desc.owner + ')' : key;
      label.textContent = key;
      const fieldControl = control(
        key,
        desc,
        saved[key] !== undefined ? saved[key] : desc.value,
        m.node.parentName
      );
      row.appendChild(label);
      row.appendChild(fieldControl);
      body.appendChild(row);
    }
    app.appendChild(section);
  }

  // Tags Section
  const tagSection = renderTagsSection(tags);
  app.appendChild(tagSection);

  // Attributes Section
  const attrSection = renderAttributesSection(attributes);
  app.appendChild(attrSection);
}

function renderTagsSection(tags) {
  const section = document.createElement('section');
  section.className = 'group';

  const header = document.createElement('div');
  header.className = 'group-header';
  const title = document.createElement('h3');
  title.textContent = 'Tags';
  const addBtn = document.createElement('button');
  addBtn.type = 'button';
  addBtn.className = 'header-add-btn';
  addBtn.title = 'Add Tag';
  addBtn.textContent = '+';
  header.appendChild(title);
  header.appendChild(addBtn);
  section.appendChild(header);

  const body = document.createElement('div');
  body.className = 'group-body';

  const currentTags = Array.isArray(tags) ? [...tags] : [];

  const update = () => {
    vscode.postMessage({ type: 'updateTags', tags: currentTags });
  };

  const addRow = document.createElement('div');
  addRow.className = 'row';
  addRow.style.display = 'none';
  addRow.style.display = 'flex';
  addRow.style.alignItems = 'center';
  addRow.style.gap = '4px';
  addRow.style.display = 'none';

  const input = document.createElement('input');
  input.type = 'text';
  input.className = 'input';
  input.placeholder = 'Name';
  input.style.flex = '1';
  input.style.minWidth = '0';

  const addWrap = document.createElement('div');
  addWrap.style.display = 'flex';
  addWrap.style.gap = '4px';
  addWrap.style.flexShrink = '0';

  const confirmBtn = document.createElement('button');
  confirmBtn.type = 'button';
  confirmBtn.className = 'btn';
  confirmBtn.textContent = 'Add';

  const cancelBtn = document.createElement('button');
  cancelBtn.type = 'button';
  cancelBtn.className = 'btn btn-secondary';
  cancelBtn.textContent = 'Cancel';

  addWrap.appendChild(confirmBtn);
  addWrap.appendChild(cancelBtn);
  addRow.appendChild(input);
  addRow.appendChild(addWrap);

  const listContainer = document.createElement('div');

  const renderTags = () => {
    listContainer.innerHTML = '';
    const isAdding = addRow.style.display !== 'none';
    if (currentTags.length === 0 && !isAdding) {
      const emptyRow = document.createElement('div');
      emptyRow.className = 'row';
      const emptyLabel = document.createElement('label');
      emptyLabel.className = 'label';
      emptyLabel.style.opacity = '0.6';
      emptyLabel.style.fontStyle = 'italic';
      emptyLabel.textContent = 'No Tags';

      emptyRow.appendChild(emptyLabel);
      listContainer.appendChild(emptyRow);
      return;
    }

    for (let i = 0; i < currentTags.length; i++) {
      const tag = currentTags[i];
      const row = document.createElement('div');
      row.className = 'row';

      const label = document.createElement('label');
      label.className = 'label';
      label.title = tag;
      label.textContent = tag;

      const controlWrap = document.createElement('div');
      controlWrap.style.display = 'flex';
      controlWrap.style.justifyContent = 'flex-end';
      controlWrap.style.alignItems = 'center';
      controlWrap.style.minWidth = '0';

      const delBtn = document.createElement('button');
      delBtn.type = 'button';
      delBtn.className = 'btn-icon-danger';
      delBtn.title = 'Remove tag';
      delBtn.textContent = '×';
      delBtn.onclick = () => {
        currentTags.splice(i, 1);
        renderTags();
        update();
      };

      controlWrap.appendChild(delBtn);
      row.appendChild(label);
      row.appendChild(controlWrap);
      listContainer.appendChild(row);
    }
  };

  const addTag = () => {
    const val = input.value.trim();
    if (val && !currentTags.includes(val)) {
      currentTags.push(val);
      input.value = '';
      addRow.style.display = 'none';
      renderTags();
      update();
    }
  };

  addBtn.onclick = () => {
    const opening = addRow.style.display === 'none';
    addRow.style.display = opening ? 'flex' : 'none';
    renderTags();
    if (opening) input.focus();
  };

  cancelBtn.onclick = () => {
    input.value = '';
    addRow.style.display = 'none';
    renderTags();
  };

  confirmBtn.onclick = addTag;
  input.onkeydown = (e) => {
    if (e.key === 'Enter') {
      e.preventDefault();
      addTag();
    } else if (e.key === 'Escape') {
      input.value = '';
      addRow.style.display = 'none';
      renderTags();
    }
  };

  renderTags();
  body.appendChild(listContainer);
  body.appendChild(addRow);
  section.appendChild(body);
  return section;
}

function renderAttributesSection(attributes) {
  const section = document.createElement('section');
  section.className = 'group';

  const header = document.createElement('div');
  header.className = 'group-header';
  const title = document.createElement('h3');
  title.textContent = 'Attributes';
  const addBtn = document.createElement('button');
  addBtn.type = 'button';
  addBtn.className = 'header-add-btn';
  addBtn.title = 'Add Attribute';
  addBtn.textContent = '+';
  header.appendChild(title);
  header.appendChild(addBtn);
  section.appendChild(header);

  const body = document.createElement('div');
  body.className = 'group-body';

  const currentAttrs = attributes && typeof attributes === 'object' ? { ...attributes } : {};

  const addRow = document.createElement('div');
  addRow.className = 'row';
  addRow.style.display = 'none';

  const nameInput = document.createElement('input');
  nameInput.type = 'text';
  nameInput.className = 'input';
  nameInput.placeholder = 'Name';

  const actionsWrap = document.createElement('div');
  actionsWrap.style.display = 'flex';
  actionsWrap.style.gap = '4px';
  actionsWrap.style.minWidth = '0';

  const typeSelect = document.createElement('select');
  typeSelect.className = 'input';
  const types = [
    'string',
    'boolean',
    'number',
    'UDim',
    'UDim2',
    'BrickColor',
    'Color3',
    'Vector2',
    'Vector3',
    'CFrame',
    'NumberSequence',
    'ColorSequence',
    'NumberRange',
    'Rect',
    'Font',
    'Instance',
  ];
  for (const t of types) {
    const opt = document.createElement('option');
    opt.value = t;
    opt.textContent = t;
    typeSelect.appendChild(opt);
  }

  const saveBtn = document.createElement('button');
  saveBtn.type = 'button';
  saveBtn.className = 'btn';
  saveBtn.textContent = 'Add';

  const cancelBtn = document.createElement('button');
  cancelBtn.type = 'button';
  cancelBtn.className = 'btn btn-secondary';
  cancelBtn.textContent = 'Cancel';

  actionsWrap.appendChild(typeSelect);
  actionsWrap.appendChild(saveBtn);
  actionsWrap.appendChild(cancelBtn);
  addRow.appendChild(nameInput);
  addRow.appendChild(actionsWrap);

  const listContainer = document.createElement('div');

  const renderAttrs = () => {
    listContainer.innerHTML = '';
    const entries = Object.entries(currentAttrs);
    const isAdding = addRow.style.display !== 'none';
    if (entries.length === 0 && !isAdding) {
      const emptyRow = document.createElement('div');
      emptyRow.className = 'row';
      const emptyLabel = document.createElement('label');
      emptyLabel.className = 'label';
      emptyLabel.style.opacity = '0.6';
      emptyLabel.style.fontStyle = 'italic';
      emptyLabel.textContent = 'No Attributes';

      emptyRow.appendChild(emptyLabel);
      listContainer.appendChild(emptyRow);
      return;
    }

    for (const [attrName, attrVal] of entries) {
      const row = document.createElement('div');
      row.className = 'row';

      const label = document.createElement('label');
      label.className = 'label';
      label.title = attrName;
      label.textContent = attrName;

      let actualType = 'string';
      let actualValue = attrVal;
      if (attrVal && typeof attrVal === 'object' && attrVal.type !== undefined) {
        actualType = attrVal.type;
        actualValue = attrVal.value;
      } else if (typeof attrVal === 'boolean') {
        actualType = 'boolean';
      } else if (typeof attrVal === 'number') {
        actualType = 'number';
      } else if (typeof attrVal === 'string' && (attrVal.startsWith('#') || attrVal.startsWith('rgb'))) {
        actualType = 'Color3';
      } else if (Array.isArray(attrVal)) {
        if (attrVal.length === 2) actualType = 'Vector2';
        else if (attrVal.length === 3) actualType = 'Vector3';
        else if (attrVal.length === 4) actualType = 'UDim2';
        else if (attrVal.length >= 6) actualType = 'CFrame';
      }

      const fieldControl = control(
        attrName,
        { type: actualType, category: 'Attributes' },
        actualValue,
        undefined,
        (key, val) => {
          if (actualType === 'string' || actualType === 'boolean' || actualType === 'number') {
            currentAttrs[attrName] = val;
            vscode.postMessage({ type: 'setAttribute', name: attrName, value: val });
          } else {
            const typedObj = { type: actualType, value: val };
            currentAttrs[attrName] = typedObj;
            vscode.postMessage({ type: 'setAttribute', name: attrName, value: typedObj });
          }
        }
      );

      const controlWrap = document.createElement('div');
      controlWrap.className = 'control-with-action';

      const delBtn = document.createElement('button');
      delBtn.type = 'button';
      delBtn.className = 'btn-icon-danger';
      delBtn.title = 'Delete attribute';
      delBtn.textContent = '×';
      delBtn.onclick = () => {
        delete currentAttrs[attrName];
        renderAttrs();
        vscode.postMessage({ type: 'deleteAttribute', name: attrName });
      };

      controlWrap.appendChild(fieldControl);
      controlWrap.appendChild(delBtn);

      row.appendChild(label);
      row.appendChild(controlWrap);
      listContainer.appendChild(row);
    }
  };

  addBtn.onclick = () => {
    const opening = addRow.style.display === 'none';
    addRow.style.display = opening ? 'grid' : 'none';
    renderAttrs();
    if (opening) nameInput.focus();
  };

  cancelBtn.onclick = () => {
    nameInput.value = '';
    addRow.style.display = 'none';
    renderAttrs();
  };

  saveBtn.onclick = () => {
    const name = nameInput.value.trim();
    const type = typeSelect.value;
    if (!name) return;

    let defaultVal = '';
    if (type === 'boolean') defaultVal = false;
    else if (type === 'number') defaultVal = 0;
    else if (type === 'Color3') defaultVal = '#FFFFFF';
    else if (type === 'BrickColor') defaultVal = 'Medium stone grey';
    else if (type === 'UDim') defaultVal = '{0, 0}';
    else if (type === 'UDim2') defaultVal = '{0, 0}, {0, 0}';
    else if (type === 'Vector2') defaultVal = '0, 0';
    else if (type === 'Vector3') defaultVal = '0, 0, 0';
    else if (type === 'CFrame') defaultVal = '{0, 0, 0}, {0, 0, 0}';
    else if (type === 'NumberSequence') defaultVal = '0 0 0';
    else if (type === 'ColorSequence') defaultVal = '0 #FFFFFF 0';
    else if (type === 'NumberRange') defaultVal = '0 100';
    else if (type === 'Rect') defaultVal = '0, 0, 0, 0';
    else if (type === 'Font') defaultVal = 'rbxasset://fonts/families/SourceSansPro.json';
    else if (type === 'Instance') defaultVal = '';
    else defaultVal = '';

    let toStore = defaultVal;
    if (type !== 'string' && type !== 'number' && type !== 'boolean') {
      toStore = { type: type, value: defaultVal };
    }

    currentAttrs[name] = toStore;
    nameInput.value = '';
    addRow.style.display = 'none';
    renderAttrs();
    vscode.postMessage({ type: 'setAttribute', name, value: toStore });
  };

  nameInput.onkeydown = (e) => {
    if (e.key === 'Enter') {
      e.preventDefault();
      saveBtn.click();
    } else if (e.key === 'Escape') {
      nameInput.value = '';
      addRow.style.display = 'none';
      renderAttrs();
    }
  };

  renderAttrs();
  body.appendChild(listContainer);
  body.appendChild(addRow);
  section.appendChild(body);
  return section;
}

function control(key, desc, value, parentName, customSend) {
  const doSend = customSend || send;
  const type = desc.type || 'string';
  if (key === 'Parent' || type === 'Instance') {
    return instanceControl(key, value, parentName);
  }
  if (desc.locked || desc.editable === false || key === 'ClassName') {
    return readOnlyControl(value, desc.readOnlyReason || 'Read-only property');
  }
  if (type === 'boolean') {
    const input = document.createElement('input');
    input.type = 'checkbox';
    input.checked = value === true || value === 'true';
    input.onchange = () => doSend(key, input.checked);
    return input;
  }
  if (type === 'Color3' || type === 'Color3uint8') {
    return colorControl(key, value, doSend);
  }
  if (type === 'Enum') {
    return enumControl(key, desc, value, doSend);
  }
  if (type === 'CFrame' || type === 'OptionalCFrame') {
    return cframeControl(key, value, doSend);
  }
  if (type === 'UDim2') {
    return udim2Control(key, value, doSend);
  }
  if (type === 'UDim') {
    return udimControl(key, value, doSend);
  }
  if (type === 'Vector3' || type === 'Vector3int16') {
    return vectorControl(key, value, 3, doSend);
  }
  if (type === 'Vector2' || type === 'Vector2int16') {
    return vectorControl(key, value, 2, doSend);
  }
  if (type === 'number' || type === 'float' || type === 'double' || type === 'int' || type === 'int64') {
    return numberControl(key, value, doSend);
  }

  const input = document.createElement('input');
  input.className = 'input';
  input.type = 'text';
  input.value = display(value);
  input.title = desc.editor === 'unsupported' ? 'Unsupported structured type; value is preserved as text' : 'Edit ' + type;
  input.onchange = () => doSend(key, input.value.trim());
  input.onkeydown = (e) => {
    if (e.key === 'Enter') {
      e.preventDefault();
      doSend(key, input.value.trim());
      input.blur();
    }
  };
  return input;
}

function cframeControl(key, value, customSend) {
  const doSend = customSend || send;
  const input = document.createElement('input');
  input.className = 'input';
  input.type = 'text';
  input.value = formatCFrame(value);
  input.placeholder = '{0, 0, 0}, {0, 0, 0}';
  input.title = 'CFrame Position & Orientation: {X, Y, Z}, {RX, RY, RZ}';
  input.onchange = () => doSend(key, input.value.trim());
  input.onkeydown = (e) => {
    if (e.key === 'Enter') {
      e.preventDefault();
      doSend(key, input.value.trim());
      input.blur();
    }
  };
  return input;
}

function udim2Control(key, value, customSend) {
  const doSend = customSend || send;
  const input = document.createElement('input');
  input.className = 'input';
  input.type = 'text';
  input.value = formatUDim2(value);
  input.placeholder = '{0, 0}, {0, 0}';
  input.title = 'UDim2: {XScale, XOffset}, {YScale, YOffset}';
  input.onchange = () => doSend(key, input.value.trim());
  input.onkeydown = (e) => {
    if (e.key === 'Enter') {
      e.preventDefault();
      doSend(key, input.value.trim());
      input.blur();
    }
  };
  return input;
}

function udimControl(key, value, customSend) {
  const doSend = customSend || send;
  const input = document.createElement('input');
  input.className = 'input';
  input.type = 'text';
  input.value = formatUDim(value);
  input.placeholder = '{0, 0}';
  input.title = 'UDim: {Scale, Offset}';
  input.onchange = () => doSend(key, input.value.trim());
  input.onkeydown = (e) => {
    if (e.key === 'Enter') {
      e.preventDefault();
      doSend(key, input.value.trim());
      input.blur();
    }
  };
  return input;
}

function vectorControl(key, value, dim, customSend) {
  const doSend = customSend || send;
  const input = document.createElement('input');
  input.className = 'input';
  input.type = 'text';
  input.value = formatVector(value, dim);
  input.placeholder = dim === 3 ? '0, 0, 0' : '0, 0';
  input.title = dim === 3 ? 'Vector3: X, Y, Z' : 'Vector2: X, Y';
  input.onchange = () => doSend(key, input.value.trim());
  input.onkeydown = (e) => {
    if (e.key === 'Enter') {
      e.preventDefault();
      doSend(key, input.value.trim());
      input.blur();
    }
  };
  return input;
}

function numberControl(key, value, customSend) {
  const doSend = customSend || send;
  const input = document.createElement('input');
  input.className = 'input';
  input.type = 'number';
  input.step = 'any';
  input.value = value !== undefined && value !== null && value !== '' ? String(value) : '0';
  input.onchange = () => doSend(key, input.value.trim());
  input.onkeydown = (e) => {
    if (e.key === 'Enter') {
      e.preventDefault();
      doSend(key, input.value.trim());
      input.blur();
    }
  };
  return input;
}

function formatCFrame(val) {
  if (val === undefined || val === null || val === '') return '{0, 0, 0}, {0, 0, 0}';
  let nums = [];
  if (Array.isArray(val)) {
    nums = val.map(Number);
  } else if (typeof val === 'string') {
    nums = val.replace(/[{}\[\]()]/g, '').split(/[, ]+/).filter(Boolean).map(Number);
  }
  if (nums.length === 3) {
    return '{' + nums[0] + ', ' + nums[1] + ', ' + nums[2] + '}, {0, 0, 0}';
  }
  if (nums.length === 6) {
    return '{' + nums[0] + ', ' + nums[1] + ', ' + nums[2] + '}, {' + nums[3] + ', ' + nums[4] + ', ' + nums[5] + '}';
  }
  if (nums.length >= 12) {
    const x = nums[0], y = nums[1], z = nums[2];
    const r00 = nums[3], r01 = nums[4], r02 = nums[5];
    const r10 = nums[6], r11 = nums[7], r12 = nums[8];
    const r20 = nums[9], r21 = nums[10], r22 = nums[11];
    let pitch = 0, yaw = 0, roll = 0;
    if (r21 < 1) {
      if (r21 > -1) {
        pitch = Math.asin(-r21);
        yaw = Math.atan2(r20, r22);
        roll = Math.atan2(r01, r11);
      } else {
        pitch = Math.PI / 2;
        yaw = -Math.atan2(-r02, r00);
        roll = 0;
      }
    } else {
      pitch = -Math.PI / 2;
      yaw = Math.atan2(-r02, r00);
      roll = 0;
    }
    const toDeg = 180 / Math.PI;
    const rx = Math.round(pitch * toDeg * 1000) / 1000;
    const ry = Math.round(yaw * toDeg * 1000) / 1000;
    const rz = Math.round(roll * toDeg * 1000) / 1000;
    return '{' + x + ', ' + y + ', ' + z + '}, {' + rx + ', ' + ry + ', ' + rz + '}';
  }
  return String(val);
}

function formatUDim2(val) {
  if (val === undefined || val === null || val === '') return '{0, 0}, {0, 0}';
  let nums = [];
  if (Array.isArray(val)) {
    nums = val.map(Number);
  } else if (typeof val === 'string') {
    nums = val.replace(/[{}\[\]()]/g, '').split(/[, ]+/).filter(Boolean).map(Number);
  }
  if (nums.length >= 4) {
    return '{' + nums[0] + ', ' + nums[1] + '}, {' + nums[2] + ', ' + nums[3] + '}';
  }
  return String(val);
}

function formatUDim(val) {
  if (val === undefined || val === null || val === '') return '{0, 0}';
  let nums = [];
  if (Array.isArray(val)) {
    nums = val.map(Number);
  } else if (typeof val === 'string') {
    nums = val.replace(/[{}\[\]()]/g, '').split(/[, ]+/).filter(Boolean).map(Number);
  }
  if (nums.length >= 2) {
    return '{' + nums[0] + ', ' + nums[1] + '}';
  }
  return String(val);
}

function formatVector(val, dim) {
  if (val === undefined || val === null || val === '') return dim === 3 ? '0, 0, 0' : '0, 0';
  if (Array.isArray(val)) return val.join(', ');
  if (typeof val === 'string') return val.replace(/[{}\[\]()]/g, '').trim();
  return String(val);
}

function instanceDisplay(value) {
  const text = display(value).replace(/[\\/]$/, '');
  if (!text) return '';
  const parts = text.split(/[\\/]/);
  return parts[parts.length - 1] || text;
}

function instanceControl(key, value, parentName) {
  const button = document.createElement('button');
  button.type = 'button';
  button.className = 'input parent-picker';
  const isParent = key === 'Parent';
  button.textContent = isParent ? (parentName || 'Workspace') : (instanceDisplay(value) || 'Select Instance…');
  button.title = isParent ? 'Select a new parent in the Rovue Explorer' : 'Select an instance in the Rovue Explorer';
  button.onclick = () => {
    button.classList.add('picking');
    button.textContent = 'Select in Explorer…';
    vscode.postMessage({ type: 'pickInstance', key });
  };
  return button;
}

function readOnlyControl(value, reason) {
  const input = document.createElement('input');
  input.className = 'input';
  input.value = display(value);
  input.disabled = true;
  input.title = reason;
  return input;
}

function enumControl(key, desc, value, customSend) {
  const doSend = customSend || send;
  const select = document.createElement('select');
  const options = Array.isArray(desc.options) ? desc.options : [];
  for (const optionValue of options.length ? options : [value]) {
    const option = document.createElement('option');
    option.textContent = optionValue;
    option.value = optionValue;
    option.selected = String(optionValue) === String(value);
    select.appendChild(option);
  }
  select.onchange = () => doSend(key, select.value);
  return select;
}

function colorControl(key, value, customSend) {
  const doSend = customSend || send;
  const normalized = normalizeColor(value) || '#FFFFFF';
  const wrapper = document.createElement('div');
  wrapper.className = 'color-control';
  const swatch = document.createElement('span');
  swatch.className = 'color-swatch';
  const picker = document.createElement('input');
  picker.type = 'color';
  picker.value = normalized;
  picker.title = 'Choose a color';
  const hex = document.createElement('input');
  hex.className = 'input color-hex';
  hex.type = 'text';
  hex.value = normalized;
  hex.maxLength = 7;
  hex.placeholder = '#RRGGBB';
  hex.setAttribute('aria-label', key + ' hex color');

  function update(next, commit) {
    const parsed = normalizeColor(next);
    if (!parsed) {
      hex.classList.add('invalid');
      return;
    }
    hex.classList.remove('invalid');
    picker.value = parsed;
    hex.value = parsed;
    if (commit) doSend(key, parsed);
  }

  picker.onchange = () => update(picker.value, true);
  hex.onchange = () => update(hex.value, true);
  hex.onkeydown = (event) => {
    if (event.key === 'Enter') {
      event.preventDefault();
      update(hex.value, true);
      hex.blur();
    }
  };

  swatch.appendChild(picker);
  wrapper.appendChild(swatch);
  wrapper.appendChild(hex);
  return wrapper;
}

function normalizeColor(raw) {
  if (raw === undefined || raw === null) return undefined;
  const text = String(raw).trim();
  const rgb = text.match(/^(?:rgb\s*\(\s*)?(\d{1,3})\s*[, ]\s*(\d{1,3})\s*[, ]\s*(\d{1,3})\s*\)?$/i);
  if (rgb) {
    const r = Math.min(255, Math.max(0, parseInt(rgb[1], 10)));
    const g = Math.min(255, Math.max(0, parseInt(rgb[2], 10)));
    const b = Math.min(255, Math.max(0, parseInt(rgb[3], 10)));
    return '#' + [r, g, b].map(x => x.toString(16).padStart(2, '0')).join('').toUpperCase();
  }
  const hex = text.replace(/^#/, '');
  if (/^[0-9A-Fa-f]{6}$/.test(hex)) {
    return '#' + hex.toUpperCase();
  }
  return undefined;
}

function send(key, value) {
  vscode.postMessage({ type: 'set', key, value });
}

function display(value) {
  if (value === undefined || value === null) return '';
  if (Array.isArray(value)) return value.map(display).join(', ');
  if (typeof value === 'object') return Object.values(value).map(display).join(', ');
  return String(value).replace(/[{}]/g, '');
}

function escapeHtml(value) {
  return String(value).replace(/[&<>\"]/g, (c) => ({
    '&': '&amp;',
    '<': '&lt;',
    '>': '&gt;',
    '\\"': '&quot;',
  }[c] || c));
}

vscode.postMessage({ type: 'ready' });
