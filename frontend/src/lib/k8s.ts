import {
  type ManagedKind,
  type ManagedResource,
  listManagedResources
} from '#lib/client/index.ts';

export const MANAGED_ERROR =
  'Values managed by Kubernetes cannot be changed here';

/** Everything that is managed by Kubernetes and visible to the user. */
export const loadManaged = async (
  fetch: typeof globalThis.fetch
): Promise<ManagedResource[]> => {
  const { data } = await listManagedResources({ fetch });
  return data ?? [];
};

const resourceOf = (managed: ManagedResource[], id?: string) =>
  managed.find((r) => r.id === id && !r.member_id);

export const isManaged = (managed: ManagedResource[], id?: string): boolean =>
  resourceOf(managed, id) !== undefined;

/** Fields of the object that can not be edited. */
export const managedFields = (
  managed: ManagedResource[],
  id?: string
): string[] => resourceOf(managed, id)?.fields ?? [];

/** Ids that must stay linked to the object, which can be on either side. */
export const managedLinks = (
  managed: ManagedResource[],
  kind: ManagedKind,
  id?: string
): string[] =>
  managed
    .filter((r) => r.kind === kind && r.member_id)
    .flatMap((r) => {
      if (r.id === id) {
        return [r.member_id!];
      }
      return r.member_id === id ? [r.id] : [];
    });
