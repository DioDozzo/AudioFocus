/** The newer version, and how the update is going (UpdateView in update.rs). */
export interface Update { version: string; updating: boolean; percent: number | null; failed: "download" | "not-ours" | "install" | null }
