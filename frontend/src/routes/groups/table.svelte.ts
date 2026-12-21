import { renderComponent } from '@tanstack/svelte-table';
import {
  type TableColumnDef,
  createColumn
} from '@profidev/pleiades/components/table/helpers.svelte';
import { isManaged } from '#lib/k8s.ts';
import { Permission } from '#lib/permissions.svelte.ts';
import type {
  GroupInfo,
  ManagedResource,
  SimpleUserInfo,
  UserInfo
} from '#lib/client/index.ts';
import Actions from '@profidev/pleiades/components/table/actions.svelte';

export const columns = ({
  deleteGroup,
  managed = [],
  user,
  admin_group
}: {
  deleteGroup: (group: GroupInfo) => void;
  managed?: ManagedResource[];
  user?: UserInfo;
  admin_group?: string;
}): TableColumnDef<GroupInfo>[] => [
  createColumn('name', 'Name'),
  createColumn(
    'permissions',
    'Permissions',
    (permissions: string[]) => permissions.join(', ') || '-'
  ),
  createColumn(
    'users',
    'Users',
    (users: SimpleUserInfo[]) => users.map((u) => u.name).join(', ') || '-'
  ),
  createColumn('id', 'UUID'),
  {
    accessorKey: 'actions',
    cell: ({ row }) => {
      const disabled = !user
        ? true
        : !user?.permissions.includes(Permission.GROUP_EDIT) ||
          row.original.permissions.some((p) => !user?.permissions.includes(p));

      return renderComponent(Actions, {
        delete_disabled:
          disabled ||
          row.original.id === admin_group ||
          isManaged(managed, row.original.id),
        edit: `/groups/${row.original.id}`,
        edit_disabled: disabled,
        remove: () => deleteGroup(row.original)
      });
    },
    enableHiding: false,
    header: () => {}
  }
];
