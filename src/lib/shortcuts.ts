export type ShortcutAction =
  | 'help'
  | 'close'
  | 'relayout'
  | 'fit'
  | 'unpin'
  | 'zoomIn'
  | 'zoomOut'
  | 'toggleSketch'
  | 'toggleCode'
  | 'toggleEngine';

export interface ShortcutEntry {
  action: Exclude<ShortcutAction, 'close'>;
  keys: readonly string[];
  label: string;
}

export interface CanvasGesture {
  keys: readonly string[];
  label: string;
}

export const CANVAS_GESTURES: readonly CanvasGesture[] = [
  { keys: ['Drag'], label: 'Move node or group title live' },
  { keys: ['Scroll'], label: 'Zoom at cursor' },
  { keys: ['Drag canvas'], label: 'Pan view' },
  { keys: ['Click swatch'], label: 'Change class color in Legend' },
];

export const KEYBOARD_SHORTCUTS: readonly ShortcutEntry[] = [
  { action: 'relayout', keys: ['R'], label: 'Re-layout diagram' },
  { action: 'fit', keys: ['F', '0'], label: 'Fit to view' },
  { action: 'unpin', keys: ['U'], label: 'Unpin all nodes' },
  { action: 'zoomIn', keys: ['+'], label: 'Zoom in' },
  { action: 'zoomOut', keys: ['−'], label: 'Zoom out' },
  { action: 'toggleSketch', keys: ['S'], label: 'Toggle Sketch mode' },
  { action: 'toggleCode', keys: ['C'], label: 'Toggle Code pane' },
  { action: 'toggleEngine', keys: ['E'], label: 'Toggle Engine panel' },
  { action: 'help', keys: ['?'], label: 'Toggle Help & shortcuts' },
];

export interface KeyEventLike {
  key: string;
  metaKey: boolean;
  ctrlKey: boolean;
  altKey: boolean;
  shiftKey: boolean;
  target: EventTarget | null;
}

export function isEditableTarget(target: EventTarget | null): boolean {
  if (!target || typeof target !== 'object') return false;
  const el = target as { tagName?: string; isContentEditable?: boolean };
  if (el.isContentEditable) return true;
  const tag = typeof el.tagName === 'string' ? el.tagName.toUpperCase() : '';
  return tag === 'INPUT' || tag === 'TEXTAREA' || tag === 'SELECT';
}

/**
 * Map a global keydown event to a studio action, ignoring modifier combos and
 * text inputs so editor typing and browser shortcuts are never intercepted.
 */
export function matchGlobalShortcut(e: KeyEventLike): ShortcutAction | null {
  if (e.key === 'Escape') return 'close';
  if (e.metaKey || e.ctrlKey || e.altKey) return null;
  if (isEditableTarget(e.target)) return null;

  // Keys that require Shift on US and/or AZERTY layouts
  if (e.key === '?') return 'help';
  if (e.key === '+' || e.key === '=') return 'zoomIn';
  if (e.key === '-') return 'zoomOut';
  if (e.key === '0') return 'fit';

  if (e.shiftKey) return null;

  switch (e.key.toLowerCase()) {
    case 'r':
      return 'relayout';
    case 'f':
      return 'fit';
    case 'u':
      return 'unpin';
    case 's':
      return 'toggleSketch';
    case 'c':
      return 'toggleCode';
    case 'e':
      return 'toggleEngine';
    default:
      return null;
  }
}
