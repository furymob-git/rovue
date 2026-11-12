const vscode = acquireVsCodeApi();
const app = document.getElementById('app');
let activePicker = null;
let activeMenu = null;
let activeTrigger = null;
let activeSchema = {};
// The filter survives re-renders only within one selection: every render
// rebuilds the rows, so the references have to be reset with them.
let filterInput = null;
let filterQuery = '';
let filterRows = [];
let filterSections = [];
let filterExtras = [];
let filterEmpty = null;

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
  // `/` focuses the filter unless the focus is already in a control, the way
  // every properties panel with a search field behaves.
  if (event.key === '/' && !event.ctrlKey && !event.metaKey && !event.altKey) {
    const target = event.target;
    const typing =
      target instanceof HTMLElement &&
      (target.tagName === 'INPUT' ||
        target.tagName === 'SELECT' ||
        target.tagName === 'TEXTAREA' ||
        target.isContentEditable);
    if (!typing && filterInput) {
      event.preventDefault();
      filterInput.focus();
      filterInput.select();
    }
  }
});

window.addEventListener('message', (event) => {
  const m = event.data;
  if (m.type === 'empty') empty(m.message);
  if (m.type === 'error') error(m.message);
  if (m.type === 'data') render(m);
});

function empty(message) {
  app.innerHTML = '';
  const notice = document.createElement('div');
  notice.className = 'empty';
  notice.textContent = message || 'Select an instance in the Rovue Explorer.';
  app.appendChild(notice);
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
  const selectionCount = typeof m.selectionCount === 'number' ? m.selectionCount : 1;
  const single = selectionCount === 1;
  activeSchema = schema;
  activePicker = null;
  activeMenu = null;
  activeTrigger = null;
  filterRows = [];
  filterSections = [];
  filterExtras = [];
  filterEmpty = null;
  app.innerHTML = '';

  const head = document.createElement('div');
  head.className = 'header';
  const name = document.createElement('span');
  name.className = 'name';
  name.textContent = single ? m.node.name : selectionCount + ' instances selected';
  if (!single) name.title = m.selectionLabel || '';
  head.appendChild(name);

  if (single) {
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
  }
  app.appendChild(head);

  if (!single) {
    const note = document.createElement('div');
    note.className = 'selection-note';
    note.textContent = m.selectionLabel || '';
    app.appendChild(note);
  }

  const filterRow = document.createElement('div');
  filterRow.className = 'filter';
  filterInput = document.createElement('input');
  filterInput.type = 'search';
  filterInput.className = 'filter-input';
  filterInput.placeholder = 'Filter properties';
  filterInput.title = 'Filter by property name or type (press / to focus, Escape to clear)';
  filterInput.setAttribute('aria-label', 'Filter properties');
  filterInput.value = filterQuery;
  filterInput.oninput = () => {
    filterQuery = filterInput.value;
    applyFilter();
  };
  filterInput.onkeydown = (event) => {
    if (event.key === 'Escape') {
      event.stopPropagation();
      filterQuery = '';
      filterInput.value = '';
      applyFilter();
      filterInput.blur();
    }
  };
  filterRow.appendChild(filterInput);
  app.appendChild(filterRow);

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
    const sectionRows = [];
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
      const readOnly =
        desc.readOnly === true || desc.locked === true || desc.editable === false || desc.mixed === true;
      if (readOnly) row.classList.add('readonly');
      const label = document.createElement('label');
      label.className = 'label';
      // Studio's tooltip detail: the owning class, and for rows Rovue cannot
      // write, the reason the control is disabled.
      const titleParts = [key];
      if (desc.type) titleParts.push(desc.type);
      if (desc.owner) titleParts.push(desc.owner);
      if (desc.readOnlyReason) titleParts.push(desc.readOnlyReason);
      label.title = titleParts.join(' · ');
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
      sectionRows.push(row);
      filterRows.push({
        element: row,
        text: (key + ' ' + (desc.type || '') + ' ' + (desc.editor || '') + ' ' + category).toLowerCase(),
      });
    }
    app.appendChild(section);
    filterSections.push({ element: section, rows: sectionRows });
  }

  // Tags and attributes belong to one instance: a shared row would imply the
  // value applies to every selection.
  if (single) {
    const tagSection = renderTagsSection(tags);
    app.appendChild(tagSection);
    filterExtras.push(tagSection);

    const attrSection = renderAttributesSection(attributes);
    app.appendChild(attrSection);
    filterExtras.push(attrSection);
  }

  filterEmpty = document.createElement('div');
  filterEmpty.className = 'filter-empty';
  filterEmpty.textContent = selectionCount > 1 ? 'No properties in common.' : 'No properties to show.';
  filterEmpty.dataset.default = filterEmpty.textContent;
  filterEmpty.hidden = true;
  app.appendChild(filterEmpty);

  applyFilter();
}

/** Show only rows whose name, type or editor contains the filter text. */
function applyFilter() {
  const query = filterInput ? filterInput.value.trim().toLowerCase() : '';
  let visible = 0;
  for (const row of filterRows) {
    const match = !query || row.text.includes(query);
    row.element.hidden = !match;
    if (match) visible++;
  }
  for (const section of filterSections) {
    section.element.hidden = !section.rows.some((row) => !row.element.hidden);
  }
  // Tags/attributes are not property rows, so a filter hides them entirely.
  for (const extra of filterExtras) extra.hidden = query.length > 0;
  if (filterEmpty) {
    filterEmpty.textContent = query
      ? 'No properties match.'
      : filterEmpty.dataset.default || 'No properties to show.';
    filterEmpty.hidden = visible > 0;
  }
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
  const editor = desc.editor || '';
  const readOnly = desc.readOnly === true || desc.locked === true || desc.editable === false;

  if (readOnly) {
    return readOnlyControl(
      value,
      desc.readOnlyReason || 'Read-only property',
      // An opaque family has no editor: show an em dash when the engine
      // database has no default for it, instead of an empty box.
      editor === 'opaque' ? '—' : undefined
    );
  }
  // A row shared by several instances whose values disagree: showing one of
  // them would be a lie, and writing would silently overwrite all the others.
  if (desc.mixed === true) {
    return readOnlyControl(
      '',
      desc.readOnlyReason || 'The selected instances have different values. Select one instance to edit it.',
      'Mixed'
    );
  }
  if (key === 'ClassName') {
    return readOnlyControl(value, 'The class name is structural');
  }
  if (key === 'Parent' || type === 'Instance' || editor === 'instance') {
    return instanceControl(key, value, parentName);
  }

  switch (editor) {
    case 'boolean':
      return booleanControl(key, value, doSend);
    case 'number':
      return numberControl(key, value, doSend);
    case 'color':
      return colorControl(key, value, doSend);
    case 'enum':
      return enumControl(key, desc, value, doSend);
    case 'content':
      return contentControl(key, value, doSend);
    case 'vector2':
      return numericControl(key, value, ['X', 'Y'], doSend);
    case 'vector3':
      return numericControl(key, value, ['X', 'Y', 'Z'], doSend);
    case 'udim':
      return numericControl(key, value, ['Scale', 'Offset'], doSend);
    case 'udim2':
      return numericControl(key, value, ['X Scale', 'X Offset', 'Y Scale', 'Y Offset'], doSend);
    case 'cframe':
      return cframeControl(key, value, doSend);
    case 'rect':
      return numericControl(key, value, ['Min X', 'Min Y', 'Max X', 'Max Y'], doSend);
    case 'ray':
      return numericControl(
        key,
        value,
        ['Origin X', 'Origin Y', 'Origin Z', 'Dir X', 'Dir Y', 'Dir Z'],
        doSend
      );
    case 'region3':
      return numericControl(
        key,
        value,
        ['Min X', 'Min Y', 'Min Z', 'Max X', 'Max Y', 'Max Z'],
        doSend
      );
    case 'number-range':
      return numericControl(key, value, ['Min', 'Max'], doSend, [0, 1]);
    case 'physical-properties':
      return physicalPropertiesControl(key, value, doSend);
    case 'faces':
      return flagsControl(key, value, ['Top', 'Bottom', 'Left', 'Right', 'Front', 'Back'], doSend);
    case 'axes':
      return flagsControl(key, value, ['X', 'Y', 'Z'], doSend);
    case 'font':
      return fontControl(key, value, doSend);
    case 'brick-color':
      return brickColorControl(key, value, doSend);
    case 'number-sequence':
      return sequenceControl(key, value, false, doSend);
    case 'color-sequence':
      return sequenceControl(key, value, true, doSend);
    case 'date-time':
      return textControl(key, value, doSend, {
        mono: true,
        placeholder: 'YYYY-MM-DDTHH:MM:SSZ',
        title: 'ISO-8601 timestamp',
      });
    case 'tween-info':
      return tweenInfoControl(key, value, doSend);
    case 'opaque':
      return readOnlyControl(value, desc.readOnlyReason || 'Opaque Roblox value', '—');
  }

  // A schema from an older binary has no `editor`; keep the type fallbacks so
  // the panel keeps working across a mismatched CLI/extension pair.
  if (type === 'boolean') return booleanControl(key, value, doSend);
  if (type === 'Color3' || type === 'Color3uint8') return colorControl(key, value, doSend);
  if (type === 'Enum') return enumControl(key, desc, value, doSend);
  if (type === 'CFrame' || type === 'OptionalCFrame') return cframeControl(key, value, doSend);
  if (type === 'UDim2') return numericControl(key, value, ['X Scale', 'X Offset', 'Y Scale', 'Y Offset'], doSend);
  if (type === 'UDim') return numericControl(key, value, ['Scale', 'Offset'], doSend);
  if (type === 'Vector3' || type === 'Vector3int16') return numericControl(key, value, ['X', 'Y', 'Z'], doSend);
  if (type === 'Vector2' || type === 'Vector2int16') return numericControl(key, value, ['X', 'Y'], doSend);
  if (type === 'number' || type === 'float' || type === 'double' || type === 'int' || type === 'int64') {
    return numberControl(key, value, doSend);
  }
  return textControl(key, value, doSend, { title: 'Edit ' + type });
}

function textControl(key, value, customSend, options) {
  const doSend = customSend || send;
  const opts = options || {};
  const input = document.createElement('input');
  input.className = 'input' + (opts.mono ? ' mono' : '');
  input.type = 'text';
  input.value = display(value);
  if (opts.placeholder) input.placeholder = opts.placeholder;
  input.title = opts.title || 'Edit value';
  input.onchange = () => doSend(key, input.value.trim());
  input.onkeydown = (event) => {
    if (event.key === 'Enter') {
      event.preventDefault();
      doSend(key, input.value.trim());
      input.blur();
    }
  };
  return input;
}

function booleanControl(key, value, customSend) {
  const doSend = customSend || send;
  const input = document.createElement('input');
  input.type = 'checkbox';
  input.checked = value === true || value === 'true';
  input.onchange = () => doSend(key, input.checked);
  return input;
}

function contentControl(key, value, customSend) {
  return textControl(key, value, customSend, {
    mono: true,
    placeholder: 'rbxassetid://0',
    title: 'Content URI or asset id',
  });
}

function numericParts(value, count) {
  let numbers = [];
  if (Array.isArray(value)) {
    numbers = value.map(Number);
  } else if (typeof value === 'number') {
    numbers = [value];
  } else if (value !== undefined && value !== null && value !== '') {
    numbers = String(value)
      .replace(/[{}\[\]()]/g, '')
      .split(/[,; ]+/)
      .filter(Boolean)
      .map(Number);
  }
  numbers = numbers.filter((number) => Number.isFinite(number));
  while (numbers.length < count) numbers.push(0);
  return numbers.slice(0, count);
}

function numericInputs(values, labels) {
  const grid = document.createElement('div');
  grid.className = 'field-grid';
  const inputs = labels.map((label, index) => {
    const field = document.createElement('label');
    field.className = 'field';
    const caption = document.createElement('span');
    caption.textContent = label;
    const input = document.createElement('input');
    input.className = 'input';
    input.type = 'number';
    input.step = 'any';
    input.value = String(values[index]);
    field.appendChild(caption);
    field.appendChild(input);
    grid.appendChild(field);
    return input;
  });
  return { grid, inputs };
}

function readNumberInputs(inputs) {
  const values = inputs.map((input) => Number(input.value.trim()));
  return values.every((value) => Number.isFinite(value)) ? values : undefined;
}

function markInputs(inputs, valid) {
  for (const input of inputs) input.classList.toggle('invalid', !valid);
}

function numericControl(key, value, labels, customSend, defaults) {
  const doSend = customSend || send;
  const initial = defaults
    ? numericParts(value, labels.length).map((number, index) =>
        value === undefined || value === null || value === '' ? defaults[index] : number
      )
    : numericParts(value, labels.length);
  const { grid, inputs } = numericInputs(initial, labels);
  const commit = () => {
    const numbers = readNumberInputs(inputs);
    markInputs(inputs, numbers !== undefined);
    if (numbers !== undefined) doSend(key, numbers.join(', '));
  };
  for (const input of inputs) {
    input.onchange = commit;
    input.onkeydown = (event) => {
      if (event.key === 'Enter') {
        event.preventDefault();
        commit();
        input.blur();
      }
    };
  }
  return grid;
}

function physicalPropertiesControl(key, value, customSend) {
  const doSend = customSend || send;
  const wrap = document.createElement('div');
  wrap.className = 'compound-control';
  const mode = document.createElement('select');
  for (const optionValue of ['Default', 'Custom']) {
    const option = document.createElement('option');
    option.value = optionValue;
    option.textContent = optionValue;
    mode.appendChild(option);
  }
  const isDefault =
    value === undefined ||
    value === null ||
    value === '' ||
    (typeof value === 'string' && value.trim().toLowerCase() === 'default');
  mode.value = isDefault ? 'Default' : 'Custom';

  const defaults = [0.7, 0.3, 0.5, 1, 1, 1];
  const numbers = numericParts(value, 6).map((number, index) =>
    isDefault ? defaults[index] : number
  );
  const { grid, inputs } = numericInputs(numbers, [
    'Density',
    'Friction',
    'Elasticity',
    'Friction Weight',
    'Elasticity Weight',
    'Acoustic Absorption',
  ]);
  grid.hidden = isDefault;

  const commitCustom = () => {
    const values = readNumberInputs(inputs);
    markInputs(inputs, values !== undefined);
    if (values !== undefined) doSend(key, values.join(', '));
  };
  for (const input of inputs) {
    input.onchange = commitCustom;
    input.onkeydown = (event) => {
      if (event.key === 'Enter') {
        event.preventDefault();
        commitCustom();
        input.blur();
      }
    };
  }

  mode.onchange = () => {
    grid.hidden = mode.value === 'Default';
    if (mode.value === 'Default') doSend(key, 'Default');
    else commitCustom();
  };

  wrap.appendChild(mode);
  wrap.appendChild(grid);
  return wrap;
}

function parseFlagSet(value) {
  const tokens = Array.isArray(value)
    ? value.map(String)
    : String(value === undefined || value === null ? '' : value).split(',');
  return new Set(tokens.map((token) => token.trim().toLowerCase()).filter(Boolean));
}

function flagsControl(key, value, labels, customSend) {
  const doSend = customSend || send;
  const selected = parseFlagSet(value);
  const grid = document.createElement('div');
  grid.className = 'flags-grid';
  const boxes = labels.map((label) => {
    const wrap = document.createElement('label');
    wrap.className = 'flag';
    const input = document.createElement('input');
    input.type = 'checkbox';
    input.checked = selected.has(label.toLowerCase());
    input.onchange = () => {
      const chosen = labels.filter((_, index) => boxes[index].checked);
      doSend(key, chosen.length ? chosen.join(', ') : 'none');
    };
    const caption = document.createElement('span');
    caption.textContent = label;
    wrap.appendChild(input);
    wrap.appendChild(caption);
    grid.appendChild(wrap);
    return input;
  });
  return grid;
}

function fontControl(key, value, customSend) {
  const doSend = customSend || send;
  const parts = String(value === undefined || value === null ? '' : value).split(',');
  const family = (parts[0] || 'rbxasset://fonts/families/SourceSansPro.json').trim();
  const weight = (parts[1] || 'Regular').trim();
  const style = (parts[2] || 'Normal').trim();
  const weights = Array.isArray(activeSchema.FontWeights) && activeSchema.FontWeights.length
    ? activeSchema.FontWeights
    : ['Thin', 'ExtraLight', 'Light', 'Regular', 'Medium', 'SemiBold', 'Bold', 'ExtraBold', 'Heavy'];
  const styles = Array.isArray(activeSchema.FontStyles) && activeSchema.FontStyles.length
    ? activeSchema.FontStyles
    : ['Normal', 'Italic'];

  const wrap = document.createElement('div');
  wrap.className = 'compound-control';
  const familyInput = textControl(key, family, () => commit(), {
    mono: true,
    placeholder: 'rbxasset://fonts/families/SourceSansPro.json',
    title: 'Font family',
  });
  const weightSelect = selectFrom(weights, weight);
  const styleSelect = selectFrom(styles, style);
  weightSelect.onchange = commit;
  styleSelect.onchange = commit;

  const grid = document.createElement('div');
  grid.className = 'field-grid';
  grid.appendChild(wrapField('Family', familyInput));
  grid.appendChild(wrapField('Weight', weightSelect));
  grid.appendChild(wrapField('Style', styleSelect));
  wrap.appendChild(grid);
  return wrap;

  function commit() {
    doSend(key, `${familyInput.value.trim()}, ${weightSelect.value}, ${styleSelect.value}`);
  }
}

function wrapField(label, input) {
  const field = document.createElement('label');
  field.className = 'field';
  const caption = document.createElement('span');
  caption.textContent = label;
  field.appendChild(caption);
  field.appendChild(input);
  return field;
}

function selectFrom(options, current) {
  const select = document.createElement('select');
  for (const optionValue of options) {
    const option = document.createElement('option');
    option.value = optionValue;
    option.textContent = optionValue;
    option.selected = String(optionValue).toLowerCase() === String(current).toLowerCase();
    select.appendChild(option);
  }
  return select;
}

function brickColorControl(key, value, customSend) {
  const doSend = customSend || send;
  const options = Array.isArray(activeSchema.BrickColors) ? activeSchema.BrickColors : [];
  if (!options.length) {
    return textControl(key, value, doSend, {
      title: 'BrickColor name or number',
    });
  }

  const wrap = document.createElement('div');
  wrap.className = 'compound-control brick-control';
  const swatch = document.createElement('span');
  swatch.className = 'color-swatch brick-swatch';
  const select = document.createElement('select');
  select.className = 'input';
  let current = options[0];
  let matched = false;
  for (const option of options) {
    const item = document.createElement('option');
    item.value = option.name;
    item.textContent = option.name;
    item.selected =
      String(option.name).toLowerCase() === String(value).toLowerCase() ||
      String(option.value) === String(value);
    if (item.selected) {
      current = option;
      matched = true;
    }
    select.appendChild(item);
  }
  if (!matched && value !== undefined && value !== null && value !== '') {
    const custom = document.createElement('option');
    custom.value = String(value);
    custom.textContent = String(value) + ' (not a palette entry)';
    custom.selected = true;
    select.appendChild(custom);
    current = { name: String(value), color: normalizeColor(value) || '#808080' };
  }

  const paint = () => {
    swatch.style.background = current.color;
    swatch.title = current.name + ' · ' + current.color;
  };
  paint();

  select.onchange = () => {
    current = options.find((option) => option.name === select.value) || options[0];
    paint();
    doSend(key, select.value);
  };

  wrap.appendChild(swatch);
  wrap.appendChild(select);
  return wrap;
}

function parseSequence(value, isColor) {
  const rows = [];
  if (Array.isArray(value)) {
    for (const entry of value) {
      if (Array.isArray(entry)) {
        rows.push({
          time: Number(entry[0]),
          value: isColor ? display(entry[1]) || '#FFFFFF' : Number(entry[1]),
          envelope: Number(entry[2] === undefined ? 0 : entry[2]),
        });
      } else if (entry && typeof entry === 'object') {
        rows.push({
          time: Number(entry.time !== undefined ? entry.time : entry.Time),
          value: isColor
            ? String(entry.value !== undefined ? entry.value : entry.Value || '#FFFFFF')
            : Number(entry.value !== undefined ? entry.value : entry.Value),
          envelope: Number(entry.envelope !== undefined ? entry.envelope : entry.Envelope || 0),
        });
      }
    }
  } else if (typeof value === 'string' && value.trim()) {
    for (const segment of value.split(';')) {
      const parts = segment.trim().split(/\s+/);
      if (parts.length >= 2) {
        rows.push({
          time: Number(parts[0]),
          value: isColor ? parts[1] : Number(parts[1]),
          envelope: Number(parts[2] === undefined ? 0 : parts[2]),
        });
      }
    }
  }
  const fallback = (time) => ({ time, value: isColor ? '#FFFFFF' : time, envelope: 0 });
  if (!rows.length) rows.push(fallback(0), fallback(1));
  return rows;
}

function sequenceControl(key, value, isColor, customSend) {
  const doSend = customSend || send;
  const rows = parseSequence(value, isColor);
  const wrap = document.createElement('div');
  wrap.className = 'compound-control sequence-control';
  const list = document.createElement('div');
  list.className = 'keypoints';
  const add = document.createElement('button');
  add.type = 'button';
  add.className = 'btn btn-secondary';
  add.textContent = '+ Keypoint';

  const commit = () => {
    if (rows.length < 2) return;
    const ordered = [...rows].sort((left, right) => left.time - right.time);
    const serialized = ordered.map((row) =>
      isColor
        ? `${row.time} ${normalizeColor(row.value) || '#FFFFFF'}`
        : `${row.time} ${row.value} ${row.envelope}`
    );
    doSend(key, serialized.join('; '));
  };

  const render = () => {
    list.innerHTML = '';
    rows.forEach((row, index) => {
      const line = document.createElement('div');
      line.className = 'keypoint-row';
      const time = numberField(row.time, (next) => {
        row.time = next;
        commit();
      });
      const valueField = isColor
        ? colorField(row.value, (next) => {
            row.value = next;
            commit();
          })
        : numberField(row.value, (next) => {
            row.value = next;
            commit();
          });
      line.appendChild(wrapField('Time', time));
      line.appendChild(wrapField(isColor ? 'Color' : 'Value', valueField));
      if (!isColor) {
        const envelope = numberField(row.envelope, (next) => {
          row.envelope = next;
          commit();
        });
        line.appendChild(wrapField('Envelope', envelope));
      }
      const remove = document.createElement('button');
      remove.type = 'button';
      remove.className = 'btn-icon-danger';
      remove.title = 'Remove keypoint';
      remove.textContent = '×';
      remove.disabled = rows.length <= 2;
      remove.onclick = () => {
        rows.splice(index, 1);
        render();
        commit();
      };
      line.appendChild(remove);
      list.appendChild(line);
    });
  };

  add.onclick = () => {
    const last = rows[rows.length - 1] || { time: 1, value: isColor ? '#FFFFFF' : 1, envelope: 0 };
    rows.push({ ...last, time: Math.min(1, last.time + 0.1) });
    render();
    commit();
  };

  render();
  wrap.appendChild(list);
  wrap.appendChild(add);
  return wrap;
}

function numberField(value, onChange) {
  const input = document.createElement('input');
  input.className = 'input';
  input.type = 'number';
  input.step = 'any';
  input.value = String(value);
  input.onchange = () => {
    const next = Number(input.value.trim());
    if (Number.isFinite(next)) {
      input.classList.remove('invalid');
      onChange(next);
    } else {
      input.classList.add('invalid');
    }
  };
  return input;
}

function colorField(value, onChange) {
  const input = document.createElement('input');
  input.type = 'color';
  input.className = 'input color-field';
  input.value = normalizeColor(value) || '#FFFFFF';
  input.onchange = () => onChange(input.value);
  return input;
}

function tweenInfoControl(key, value, customSend) {
  const doSend = customSend || send;
  const parts = String(value === undefined || value === null ? '' : value).split(',');
  const numbers = [Number(parts[0] || 1), Number(parts[1] || 0), Number(parts[4] || 0)];
  const easingStyle = (parts[2] || 'Quad').trim();
  const easingDirection = (parts[3] || 'Out').trim();
  const reverses = String(parts[5] || 'false').trim().toLowerCase() === 'true';

  const styles = Array.isArray(activeSchema.EasingStyles) && activeSchema.EasingStyles.length
    ? activeSchema.EasingStyles
    : ['Linear', 'Sine', 'Back', 'Quad', 'Quart', 'Quint', 'Bounce', 'Elastic', 'Exponential', 'Circular', 'Cubic'];
  const directions = Array.isArray(activeSchema.EasingDirections) && activeSchema.EasingDirections.length
    ? activeSchema.EasingDirections
    : ['In', 'Out', 'InOut'];

  const { grid, inputs } = numericInputs(numbers, ['Time', 'Delay', 'Repeat']);
  const styleSelect = selectFrom(styles, easingStyle);
  const directionSelect = selectFrom(directions, easingDirection);
  const reverseWrap = document.createElement('label');
  reverseWrap.className = 'flag';
  const reverseInput = document.createElement('input');
  reverseInput.type = 'checkbox';
  reverseInput.checked = reverses;
  reverseWrap.appendChild(reverseInput);
  const reverseLabel = document.createElement('span');
  reverseLabel.textContent = 'Reverses';
  reverseWrap.appendChild(reverseLabel);

  const commit = () => {
    const values = readNumberInputs(inputs);
    markInputs(inputs, values !== undefined);
    if (values === undefined) return;
    doSend(
      key,
      `${values[0]}, ${values[1]}, ${styleSelect.value}, ${directionSelect.value}, ${values[2]}, ${reverseInput.checked}`
    );
  };
  for (const input of inputs) input.onchange = commit;
  styleSelect.onchange = commit;
  directionSelect.onchange = commit;
  reverseInput.onchange = commit;

  const wrap = document.createElement('div');
  wrap.className = 'compound-control';
  grid.appendChild(wrapField('Style', styleSelect));
  grid.appendChild(wrapField('Direction', directionSelect));
  grid.appendChild(reverseWrap);
  wrap.appendChild(grid);
  return wrap;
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

function readOnlyControl(value, reason, emptyPlaceholder) {
  const input = document.createElement('input');
  input.className = 'input readonly-value';
  const text = display(value);
  input.value = text || emptyPlaceholder || '';
  input.disabled = true;
  // The full value goes in the tooltip: a long opaque default (a 32-character
  // UniqueId, a byte preview) is clipped by the column width.
  input.title = input.value ? reason + ' · ' + input.value : reason;
  return input;
}

function enumControl(key, desc, value, customSend) {
  const doSend = customSend || send;
  const options = Array.isArray(desc.options) ? desc.options : [];
  if (!options.length) {
    // An engine-only enum the bundled database does not know: a one-option
    // dropdown would be a dead end, so fall back to the canonical name.
    return textControl(key, value, doSend, {
      title: 'Enum item name',
    });
  }
  const select = document.createElement('select');
  for (const optionValue of options) {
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
  if (Array.isArray(value)) {
    if (value.length && Array.isArray(value[0])) {
      return value.map((row) => row.map(display).join(' ')).join('; ');
    }
    return value.map(display).join(', ');
  }
  if (typeof value === 'object') {
    try {
      return JSON.stringify(value);
    } catch {
      return String(value);
    }
  }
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
