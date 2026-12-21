import { renderComponent } from '@tanstack/svelte-table';
import {
  type TableColumnDef,
  createColumn
} from '@profidev/pleiades/components/table/helpers.svelte';
import { isManaged } from '#lib/k8s.ts';
import { DEFAULT_SCOPES, Permission } from '#lib/permissions.svelte.ts';
import type {
  ManagedResource,
  OAuthScopeInfo,
  SimpleOAuthPolicyInfo,
  UserInfo
} from '#lib/client/index.ts';
import Actions from '@profidev/pleiades/components/table/actions.svelte';

export const columns = ({
  deleteScope,
  managed = [],
  user
}: {
  deleteScope: (scope: OAuthScopeInfo) => void;
  managed?: ManagedResource[];
  user?: UserInfo;
}): TableColumnDef<OAuthScopeInfo>[] => [
  createColumn('name', 'Name'),
  createColumn('scope', 'Scope'),
  createColumn(
    'policies',
    'Policies',
    (policies: SimpleOAuthPolicyInfo[]) =>
      policies.map((u) => u.name).join(', ') || '-'
  ),
  createColumn('uuid', 'Uuid'),
  {
    accessorKey: 'actions',
    cell: ({ row }) => {
      const disabled = !user
        ? true
        : !user?.permissions.includes(Permission.OAUTH_SCOPE_EDIT);

      return renderComponent(Actions, {
        delete_disabled:
          disabled ||
          DEFAULT_SCOPES.includes(row.original.scope) ||
          isManaged(managed, row.original.uuid),
        edit: `/oauth-scope/${row.original.uuid}`,
        edit_disabled: disabled,
        remove: () => deleteScope(row.original)
      });
    },
    enableHiding: false,
    header: () => {}
  }
];
