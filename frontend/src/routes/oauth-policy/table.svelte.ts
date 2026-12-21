import { renderComponent } from '@tanstack/svelte-table';
import {
  type TableColumnDef,
  createColumn
} from '@profidev/pleiades/components/table/helpers.svelte';
import { isManaged } from '#lib/k8s.ts';
import { Permission } from '#lib/permissions.svelte.ts';
import type {
  ManagedResource,
  OAuthPolicyContent,
  OAuthPolicyInfo,
  UserInfo
} from '#lib/client/index.ts';
import Actions from '@profidev/pleiades/components/table/actions.svelte';

export const columns = ({
  deletePolicy,
  managed = [],
  user
}: {
  deletePolicy: (policy: OAuthPolicyInfo) => void;
  managed?: ManagedResource[];
  user?: UserInfo;
}): TableColumnDef<OAuthPolicyInfo>[] => [
  createColumn('name', 'Name'),
  createColumn('claim', 'Claim'),
  createColumn('default', 'Default Content'),
  createColumn(
    'content',
    'Group Mappings',
    (mappings: OAuthPolicyContent[]) =>
      mappings.map((u) => `${u.group_name}: ${u.content}`).join(', ') || '-'
  ),
  createColumn('uuid', 'Uuid'),
  {
    accessorKey: 'actions',
    cell: ({ row }) => {
      const disabled = !user
        ? true
        : !user?.permissions.includes(Permission.OAUTH_POLICY_EDIT);

      return renderComponent(Actions, {
        delete_disabled: disabled || isManaged(managed, row.original.uuid),
        edit: `/oauth-policy/${row.original.uuid}`,
        edit_disabled: disabled,
        remove: () => deletePolicy(row.original)
      });
    },
    enableHiding: false,
    header: () => {}
  }
];
