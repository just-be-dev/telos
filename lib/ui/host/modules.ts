// The Telos modules of the task list demo, by the name each is imported as. The
// build reads them into the bundle (lib/ui/build.ts); the tests read them from disk.
// `std/*` modules come with the runtime.

export const ENTRY = "tasks";

export const MODULES = [
  "ui",
  "tasks",
  "tasks/task",
  "tasks/search",
  "tasks/task_row",
  "tasks/composer",
  "tasks/filter_bar",
] as const;

/** Where a module's source lives, relative to lib/ui/telos/. */
export const fileOf = (module: string): string => `${module}.telos`;
