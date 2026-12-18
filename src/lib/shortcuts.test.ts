import { describe, expect, it } from 'vitest';
import {
  KEYBOARD_SHORTCUTS,
  isEditableTarget,
  matchGlobalShortcut,
  type KeyEventLike,
} from './shortcuts';

function keyEvent(overrides: Partial<KeyEventLike> & { key: string }): KeyEventLike {
  return {
    metaKey: false,
    ctrlKey: false,
    altKey: false,
    shiftKey: false,
    target: null,
    ...overrides,
  };
}

describe('isEditableTarget', () => {
  it('identifies inputs, textareas, selects, and contentEditable elements', () => {
    expect(isEditableTarget({ tagName: 'TEXTAREA' } as unknown as EventTarget)).toBe(true);
    expect(isEditableTarget({ tagName: 'input' } as unknown as EventTarget)).toBe(true);
    expect(isEditableTarget({ tagName: 'SELECT' } as unknown as EventTarget)).toBe(true);
    expect(isEditableTarget({ tagName: 'DIV', isContentEditable: true } as unknown as EventTarget)).toBe(true);
  });

  it('returns false for non-editable elements and null', () => {
    expect(isEditableTarget(null)).toBe(false);
    expect(isEditableTarget({ tagName: 'CANVAS' } as unknown as EventTarget)).toBe(false);
    expect(isEditableTarget({ tagName: 'BUTTON' } as unknown as EventTarget)).toBe(false);
  });
});

describe('matchGlobalShortcut', () => {
  it('maps single-key studio shortcuts', () => {
    expect(matchGlobalShortcut(keyEvent({ key: 'r' }))).toBe('relayout');
    expect(matchGlobalShortcut(keyEvent({ key: 'f' }))).toBe('fit');
    expect(matchGlobalShortcut(keyEvent({ key: '0' }))).toBe('fit');
    expect(matchGlobalShortcut(keyEvent({ key: 'u' }))).toBe('unpin');
    expect(matchGlobalShortcut(keyEvent({ key: 's' }))).toBe('toggleSketch');
    expect(matchGlobalShortcut(keyEvent({ key: 'c' }))).toBe('toggleCode');
    expect(matchGlobalShortcut(keyEvent({ key: 'e' }))).toBe('toggleEngine');
    expect(matchGlobalShortcut(keyEvent({ key: '+' }))).toBe('zoomIn');
    expect(matchGlobalShortcut(keyEvent({ key: '=' }))).toBe('zoomIn');
    expect(matchGlobalShortcut(keyEvent({ key: '-' }))).toBe('zoomOut');
  });

  it('supports Shift-produced keys on US and AZERTY layouts', () => {
    expect(matchGlobalShortcut(keyEvent({ key: '?', shiftKey: true }))).toBe('help');
    expect(matchGlobalShortcut(keyEvent({ key: '+', shiftKey: true }))).toBe('zoomIn');
    expect(matchGlobalShortcut(keyEvent({ key: '0', shiftKey: true }))).toBe('fit');
  });

  it('ignores Shift + letter so uppercase typing or combos do not fire accidentally', () => {
    expect(matchGlobalShortcut(keyEvent({ key: 'R', shiftKey: true }))).toBeNull();
    expect(matchGlobalShortcut(keyEvent({ key: 'F', shiftKey: true }))).toBeNull();
  });

  it('never intercepts browser modifier combos', () => {
    expect(matchGlobalShortcut(keyEvent({ key: 'r', metaKey: true }))).toBeNull();
    expect(matchGlobalShortcut(keyEvent({ key: 'c', ctrlKey: true }))).toBeNull();
    expect(matchGlobalShortcut(keyEvent({ key: 'f', altKey: true }))).toBeNull();
    expect(matchGlobalShortcut(keyEvent({ key: 's', metaKey: true }))).toBeNull();
  });

  it('ignores shortcuts while typing in editable fields, except Escape', () => {
    const textarea = { tagName: 'TEXTAREA' } as unknown as EventTarget;
    expect(matchGlobalShortcut(keyEvent({ key: 'r', target: textarea }))).toBeNull();
    expect(matchGlobalShortcut(keyEvent({ key: '?', shiftKey: true, target: textarea }))).toBeNull();
    expect(matchGlobalShortcut(keyEvent({ key: 'Escape', target: textarea }))).toBe('close');
  });

  it('lists every advertised shortcut action in KEYBOARD_SHORTCUTS', () => {
    const actions = new Set(KEYBOARD_SHORTCUTS.map((s) => s.action));
    expect(actions.has('relayout')).toBe(true);
    expect(actions.has('fit')).toBe(true);
    expect(actions.has('unpin')).toBe(true);
    expect(actions.has('help')).toBe(true);
  });
});
