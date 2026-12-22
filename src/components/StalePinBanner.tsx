'use client';

import { useMemo, useState } from 'react';
import type { PinnedNodePosition } from '@/lib/bebouTags';
import type { NodeMeta } from '@/lib/types';

interface StalePinBannerProps {
  stalePins: readonly PinnedNodePosition[];
  nodes: readonly NodeMeta[];
  pinnedIds: ReadonlySet<string>;
  onRebind: (staleId: string, targetId: string) => void;
  onRemove: (staleId: string) => void;
  onRemoveAll: () => void;
}

export default function StalePinBanner({
  stalePins,
  nodes,
  pinnedIds,
  onRebind,
  onRemove,
  onRemoveAll,
}: StalePinBannerProps) {
  const [selectedTargets, setSelectedTargets] = useState<Record<string, string>>({});

  const sortedNodes = useMemo(
    () => [...nodes].sort((a, b) => a.id.localeCompare(b.id)),
    [nodes]
  );

  const validNodeIds = useMemo(() => new Set(nodes.map((n) => n.id)), [nodes]);

  if (stalePins.length === 0) return null;

  return (
    <aside
      className="stale-pin-card"
      role="region"
      aria-label="Stale pin warnings"
    >
      <div className="stale-pin-head">
        <div className="stale-pin-title-wrap">
          <span className="stale-pin-dot" aria-hidden="true" />
          <strong>
            {stalePins.length === 1 ? '1 stale pin' : `${stalePins.length} stale pins`}
          </strong>
        </div>
        {stalePins.length > 1 && (
          <button
            type="button"
            className="stale-pin-clear-all"
            onClick={onRemoveAll}
          >
            Remove all
          </button>
        )}
      </div>

      <div className="stale-pin-list">
        {stalePins.map((pin) => {
          const rawSelected = selectedTargets[pin.id] ?? '';
          const selected = validNodeIds.has(rawSelected) ? rawSelected : '';
          return (
            <div key={pin.id} className="stale-pin-row">
              <div className="stale-pin-meta">
                <code className="stale-pin-id" title={pin.id}>
                  {pin.id}
                </code>
                <span className="stale-pin-coords">
                  ({Math.round(pin.x)}, {Math.round(pin.y)})
                </span>
                <button
                  type="button"
                  className="stale-pin-remove"
                  aria-label={`Remove stale pin ${pin.id}`}
                  title="Remove stale pin"
                  onClick={() => onRemove(pin.id)}
                >
                  ×
                </button>
              </div>

              <div className="stale-pin-actions">
                <select
                  className={`stale-pin-select${!selected ? ' is-placeholder' : ''}`}
                  aria-label={`Rebind ${pin.id} to node`}
                  value={selected}
                  disabled={sortedNodes.length === 0}
                  onChange={(e) =>
                    setSelectedTargets((prev) => ({ ...prev, [pin.id]: e.target.value }))
                  }
                >
                  <option value="">
                    {sortedNodes.length === 0 ? 'No nodes' : 'Rebind to…'}
                  </option>
                  {sortedNodes.map((n) => {
                    const cleanLabel = n.label.replace(/\s+/g, ' ').trim();
                    const baseText =
                      cleanLabel && cleanLabel !== n.id ? `${n.id} — ${cleanLabel}` : n.id;
                    const text = pinnedIds.has(n.id) ? `${baseText} (pinned)` : baseText;
                    return (
                      <option key={n.id} value={n.id}>
                        {text}
                      </option>
                    );
                  })}
                </select>
                <button
                  type="button"
                  className="btn stale-pin-rebind"
                  disabled={!selected}
                  onClick={() => {
                    if (!selected) return;
                    onRebind(pin.id, selected);
                    setSelectedTargets((prev) => {
                      const next = { ...prev };
                      delete next[pin.id];
                      return next;
                    });
                  }}
                >
                  Rebind
                </button>
              </div>
            </div>
          );
        })}
      </div>
    </aside>
  );
}
