import { Link, type LinkProps } from 'react-router-dom';
import { useWorkspaceHref } from './useWorkspaceHref';

export type WorkspaceLinkProps = LinkProps;

export function WorkspaceLink({ to, ...props }: WorkspaceLinkProps) {
  const href = useWorkspaceHref(to);
  return <Link to={href} {...props} />;
}

export default WorkspaceLink;
