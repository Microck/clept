import { Callout } from 'fumadocs-ui/components/callout';
import { Card, Cards } from 'fumadocs-ui/components/card';
import defaultMdxComponents from 'fumadocs-ui/mdx';
import type { MDXComponents } from 'mdx/types';
import { BenchmarkCommit, BenchmarkSources, BenchmarkTable } from '@/components/site/benchmark-tables';

export function getMDXComponents(components?: MDXComponents) {
  return {
    ...defaultMdxComponents,
    BenchmarkCommit,
    BenchmarkSources,
    BenchmarkTable,
    Callout,
    Card,
    Cards,
    ...components,
  } satisfies MDXComponents;
}

export const useMDXComponents = getMDXComponents;

declare global {
  type MDXProvidedComponents = ReturnType<typeof getMDXComponents>;
}
