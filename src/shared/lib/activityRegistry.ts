export type ActivityProgress = number | null;

export interface ActivitySnapshot {
  id: string;
  progress: ActivityProgress;
}

type ActivityListener = () => void;

export interface ActivityRegistry {
  register: (id: string, progress?: ActivityProgress) => void;
  update: (id: string, progress: ActivityProgress) => void;
  unregister: (id: string) => void;
  snapshot: () => ActivitySnapshot[];
  subscribe: (listener: ActivityListener) => () => void;
}

export function createActivityRegistry(): ActivityRegistry {
  const activities = new Map<string, ActivityProgress>();
  const listeners = new Set<ActivityListener>();

  const notify = () => {
    for (const listener of listeners) listener();
  };

  return {
    register: (id, progress = null) => {
      const changed = !activities.has(id) || activities.get(id) !== progress;
      activities.set(id, progress);
      if (changed) notify();
    },
    update: (id, progress) => {
      if (!activities.has(id) || activities.get(id) === progress) return;
      activities.set(id, progress);
      notify();
    },
    unregister: (id) => {
      if (!activities.delete(id)) return;
      notify();
    },
    snapshot: () => Array.from(activities, ([id, progress]) => ({ id, progress })),
    subscribe: (listener) => {
      listeners.add(listener);
      return () => {
        listeners.delete(listener);
      };
    },
  };
}
