import { describe, expect, it, vi } from 'vitest';
import type * as SvelteTable from '@tanstack/svelte-table';

vi.mock('@tanstack/svelte-table', async (importActual) => ({
  ...(await importActual<typeof SvelteTable>()),
  renderComponent: (component: unknown, props: unknown) => ({
    component,
    props
  })
}));

const { columns } = await import('#routes/oauth-scope/table.svelte.ts');
import { Permission } from '#lib/permissions.svelte.ts';
import type { UserInfo } from '#lib/client/index.ts';

// eslint-disable-next-line @typescript-eslint/no-explicit-any
const actions = (cols: any[], original: unknown) =>
  cols.find((c) => c.accessorKey === 'actions').cell({ row: { original } })
    .props;

const editor = {
  permissions: [Permission.OAUTH_SCOPE_EDIT]
} as unknown as UserInfo;

describe('oauth-scope table columns', () => {
  it('disables actions without a user', () => {
    const cols = columns({ deleteScope: () => {} });
    expect(actions(cols, { scope: 'custom', uuid: 's1' }).edit_disabled).toBe(
      true
    );
  });

  it('enables actions for a custom scope with edit permission', () => {
    const cols = columns({ deleteScope: () => {}, user: editor });
    const props = actions(cols, { scope: 'custom', uuid: 's1' });
    expect(props.edit_disabled).toBe(false);
    expect(props.delete_disabled).toBe(false);
    expect(props.edit).toBe('/oauth-scope/s1');
  });

  it('blocks deletion of a built-in default scope even with permission', () => {
    const cols = columns({ deleteScope: () => {}, user: editor });
    const props = actions(cols, { scope: 'openid', uuid: 's1' });
    expect(props.edit_disabled).toBe(false);
    expect(props.delete_disabled).toBe(true);
  });

  it('only blocks deletion of an object managed by Kubernetes', () => {
    const args = {
      deleteScope: () => {},
      managed: [{ fields: [], id: 'x1', kind: 'OAuthScope' as const }],
      user: {
        permissions: [Permission.OAUTH_SCOPE_EDIT]
      } as unknown as UserInfo
    };
    const props = actions(columns(args), { scope: 'custom', uuid: 'x1' });
    expect(props.edit_disabled).toBe(false);
    expect(props.delete_disabled).toBe(true);
  });
});
