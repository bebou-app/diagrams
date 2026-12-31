'use client';

import { useEffect, useRef } from 'react';
import { CANVAS_GESTURES, KEYBOARD_SHORTCUTS } from '@/lib/shortcuts';
import type { DiagramSyntax, DiagramTheme } from '@/lib/types';

interface HelpMenuProps {
  open: boolean;
  onToggle: () => void;
  onClose: () => void;
  theme: DiagramTheme;
  syntax: DiagramSyntax;
  pinnedCount: number;
}

export default function HelpMenu({
  open,
  onToggle,
  onClose,
  theme,
  syntax,
  pinnedCount,
}: HelpMenuProps) {
  const triggerRef = useRef<HTMLButtonElement | null>(null);
  const popoverRef = useRef<HTMLDivElement | null>(null);

  useEffect(() => {
    if (!open) return;
    const onPointerDown = (e: PointerEvent) => {
      const target = e.target as Node | null;
      if (popoverRef.current?.contains(target) || triggerRef.current?.contains(target)) return;
      onClose();
    };
    window.addEventListener('pointerdown', onPointerDown);
    return () => window.removeEventListener('pointerdown', onPointerDown);
  }, [open, onClose]);

  const bebouComment = syntax === 'mermaid' ? '%% @bebou' : '# @bebou';
  const syntaxName = syntax === 'mermaid' ? 'Mermaid' : 'D2';

  return (
    <>
      {open && (
        <div
          ref={popoverRef}
          id="help-shortcuts-popover"
          className="help-popover"
          role="dialog"
          aria-label="Help and keyboard shortcuts"
        >
          <div className="help-head">
            <strong>Help &amp; shortcuts</strong>
            <button
              type="button"
              className="help-close"
              aria-label="Close help"
              onClick={onClose}
            >
              ×
            </button>
          </div>

          <div className="help-callout">
            <div className="help-callout-head">
              <span className="help-callout-title">Diagram-as-code tags</span>
              <span className="help-keys">
                <kbd>Shift</kbd>
                <span className="help-plus">+</span>
                <kbd>Drag</kbd>
              </span>
            </div>
            <p className="help-callout-copy">
              Hold <kbd>Shift</kbd> on drop (or double-click a node) to pin it in place. Pinned
              positions, theme, style, class colors, and engine tuning are saved in source as{' '}
              <code>{bebouComment}</code> comment tags while staying valid plain {syntaxName}.
            </p>
          </div>

          <div className="help-section">
            <div className="help-section-title">Canvas</div>
            <ul className="help-list">
              {CANVAS_GESTURES.map((item) => (
                <li key={item.label} className="help-row">
                  <span>{item.label}</span>
                  <span className="help-keys">
                    {item.keys.map((k) => (
                      <kbd key={k}>{k}</kbd>
                    ))}
                  </span>
                </li>
              ))}
            </ul>
          </div>

          <div className="help-section">
            <div className="help-section-title">Keyboard</div>
            <ul className="help-list">
              {KEYBOARD_SHORTCUTS.map((item) => (
                <li key={item.action} className="help-row">
                  <span>
                    {item.label}
                    {item.action === 'unpin' && pinnedCount > 0 ? (
                      <span className="help-count"> ({pinnedCount})</span>
                    ) : null}
                  </span>
                  <span className="help-keys">
                    {item.keys.map((k, idx) => (
                      <span key={k} className="help-key-wrap">
                        {idx > 0 && <span className="help-or">/</span>}
                        <kbd>{k}</kbd>
                      </span>
                    ))}
                  </span>
                </li>
              ))}
            </ul>
          </div>

          <div className="help-section">
            <div className="help-section-title">CLI &amp; Docs</div>
            <div className="help-callout">
              <div className="help-cli-row">
                <code className="help-cmd">brew install ppaci/tap/bebou-diagrams</code>
                <a
                  className="help-doc-link"
                  href="https://github.com/bebou-app/diagrams#cli"
                  target="_blank"
                  rel="noreferrer"
                >
                  CLI docs &amp; examples →
                </a>
              </div>
            </div>
          </div>
        </div>
      )}

      <button
        ref={triggerRef}
        type="button"
        className="help-fab"
        aria-label="Help and keyboard shortcuts"
        aria-expanded={open}
        aria-controls="help-shortcuts-popover"
        title="Help & shortcuts (?)"
        style={{
          background: theme.hudBg,
          borderColor: open ? 'var(--accent)' : theme.hudBorder,
          color: open ? 'var(--accent)' : theme.hudText,
        }}
        onClick={onToggle}
      >
        <svg
          width="17"
          height="17"
          viewBox="0 0 24 24"
          fill="none"
          stroke="currentColor"
          strokeWidth="2.1"
          strokeLinecap="round"
          strokeLinejoin="round"
          aria-hidden="true"
        >
          <path d="M9.1 9a3 3 0 0 1 5.8 1c0 2-3 2.5-3 4" />
          <circle cx="12" cy="18" r="0.9" fill="currentColor" stroke="none" />
        </svg>
      </button>
    </>
  );
}
