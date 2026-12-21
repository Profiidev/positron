import { renderComponent } from '@tanstack/svelte-table';
import {
  type TableColumnDef,
  createColumn
} from '@profidev/pleiades/components/table/helpers.svelte';
import { isManaged } from '#lib/k8s.ts';
import { Permission } from '#lib/permissions.svelte.ts';
import type {
  ManagedResource,
  OAuthClientInfo,
  SimpleGroupInfo,
  SimpleOAuthScopeInfo,
  SimpleUserInfo,
  UserInfo
} from '#lib/client/index.ts';
import Actions from '@profidev/pleiades/components/table/actions.svelte';

export const columns = ({
  deleteClient,
  managed = [],
  user
}: {
  deleteClient: (client: OAuthClientInfo) => void;
  managed?: ManagedResource[];
  user?: UserInfo;
}): TableColumnDef<OAuthClientInfo>[] => [
  createColumn('name', 'Name'),
  createColumn('client_id', 'Client ID'),
  createColumn('redirect_uri', 'Redirect URI'),
  createColumn(
    'additional_redirect_uris',
    'Other Redirect URIs',
    (uris: string[]) => uris.join(', ') || '-'
  ),
  createColumn(
    'default_scope',
    'Default Scope',
    (s: SimpleOAuthScopeInfo[]) => s.map((d) => d.name).join(', ') || '-'
  ),
  createColumn(
    'group_access',
    'Groups',
    (groups: SimpleGroupInfo[]) => groups.map((u) => u.name).join(', ') || '-'
  ),
  createColumn(
    'user_access',
    'Users',
    (users: SimpleUserInfo[]) => users.map((u) => u.name).join(', ') || '-'
  ),
  {
    accessorKey: 'actions',
    cell: ({ row }) => {
      const disabled = !user
        ? true
        : !user?.permissions.includes(Permission.OAUTH_CLIENT_EDIT);

      return renderComponent(Actions, {
        delete_disabled: disabled || isManaged(managed, row.original.client_id),
        edit: `/oauth-client/${row.original.client_id}`,
        edit_disabled: disabled,
        remove: () => deleteClient(row.original)
      });
    },
    enableHiding: false,
    header: () => {}
  }
];
