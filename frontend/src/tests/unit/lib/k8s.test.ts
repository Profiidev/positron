import { describe, expect, it } from 'vitest';
import {
  isManaged,
  loadManaged,
  managedFields,
  managedLinks
} from '#lib/k8s.ts';
import { jsonFetch } from '#test_helpers/load.ts';
import type { ManagedResource } from '#lib/client/index.ts';

const managed: ManagedResource[] = [
  { fields: [], id: 'g1', kind: 'GroupMembership', member_id: 'u1' },
  { fields: ['name'], id: 'g1', kind: 'Group' },
  { fields: [], id: 'g2', kind: 'GroupMembership', member_id: 'u1' },
  { fields: [], id: 'c1', kind: 'OAuthClientAccess', member_id: 'g1' }
];

describe('managed resources', () => {
  it('only treats objects with an own resource as managed', () => {
    expect(isManaged(managed, 'g1')).toBe(true);
    expect(managedFields(managed, 'g1')).toEqual(['name']);
    // Only a link points to it
    expect(isManaged(managed, 'g2')).toBe(false);
    expect(managedFields(managed, 'g2')).toEqual([]);
    expect(isManaged(managed)).toBe(false);
  });

  it('finds links of the kind from both sides', () => {
    expect(managedLinks(managed, 'GroupMembership', 'g1')).toEqual(['u1']);
    expect(managedLinks(managed, 'GroupMembership', 'u1')).toEqual([
      'g1',
      'g2'
    ]);
    expect(managedLinks(managed, 'OAuthClientAccess', 'c1')).toEqual(['g1']);
    expect(managedLinks(managed, 'GroupMembership')).toEqual([]);
  });

  it('loads an empty list when the request fails', async () => {
    await expect(loadManaged(jsonFetch(managed))).resolves.toEqual(managed);
    await expect(loadManaged(jsonFetch({}, 500))).resolves.toEqual([]);
  });
});
