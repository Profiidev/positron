import { getDailyRandomApod } from '#lib/client/index.ts';
import type { PageLoad } from './$types';

export const load: PageLoad = ({ fetch }) => {
  const res = getDailyRandomApod({ fetch }).then(({ data, response }) => {
    if (response?.status === 410) {
      // oxlint-disable-next-line no-null
      return null;
    } else {
      return data;
    }
  });

  return {
    apodInfo: res
  };
};
