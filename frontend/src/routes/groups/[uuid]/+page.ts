import type { PageLoad } from './$types';
import { groupInfo, listUsersSimple } from '#lib/client/index.ts';
import { loadManaged } from '#lib/k8s.ts';

export const load: PageLoad = ({ params, fetch }) => {
  const resPromise = groupInfo({
    fetch,
    path: { uuid: params.uuid }
  });
  const usersPromise = listUsersSimple({ fetch });

  return {
    groupRes: resPromise,
    managed: loadManaged(fetch),
    usersPromise,
    uuid: params.uuid
  };
};
