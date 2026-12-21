import { describe, expect, it, vi } from 'vitest';
import type * as SvelteTable from '@tanstack/svelte-table';

vi.mock('@tanstack/svelte-table', async (importActual) => ({
  ...(await importActual<typeof SvelteTable>()),
  renderComponent: (component: unknown, props: unknown) => ({
    component,
    props
  })
}));

const { columns } = await import('#routes/oauth-client/table.svelte.ts');
import { Permission } from '#lib/permissions.svelte.ts';
import type { UserInfo } from '#lib/client/index.ts';

// eslint-disable-next-line @typescript-eslint/no-explicit-any
const actions = (cols: any[], original: unknown) =>
  cols.find((c) => c.accessorKey === 'actions').cell({ row: { original } })
    .props;

describe('oauth-client table columns', () => {
  it('disables actions without a user', () => {
    const cols = columns({ deleteClient: () => {} });
    expect(actions(cols, { client_id: 'c1' }).edit_disabled).toBe(true);
  });

  it('disables actions without oauth_client:edit', () => {
    const user = { permissions: [] } as unknown as UserInfo;
    const cols = columns({ deleteClient: () => {}, user });
    expect(actions(cols, { client_id: 'c1' }).delete_disabled).toBe(true);
  });

  it('enables actions with oauth_client:edit and links by client_id', () => {
    const user = {
      permissions: [Permission.OAUTH_CLIENT_EDIT]
    } as unknown as UserInfo;
    const cols = columns({ deleteClient: () => {}, user });
    const props = actions(cols, { client_id: 'c1' });
    expect(props.edit_disabled).toBe(false);
    expect(props.edit).toBe('/oauth-client/c1');
  });

  it('only blocks deletion of an object managed by Kubernetes', () => {
    const args = {
      deleteClient: () => {},
      managed: [{ fields: [], id: 'x1', kind: 'OAuthClient' as const }],
      user: {
        permissions: [Permission.OAUTH_CLIENT_EDIT]
      } as unknown as UserInfo
    };
    const props = actions(columns(args), { client_id: 'x1' });
    expect(props.edit_disabled).toBe(false);
    expect(props.delete_disabled).toBe(true);
  });
});
