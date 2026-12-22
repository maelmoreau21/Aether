import { redirect } from '@sveltejs/kit';
import { resolve } from '$app/paths';

// `/app/admin/` is what people type: the console itself lives one level below.
export function load() {
  redirect(307, resolve('admin/libraries/'));
}
