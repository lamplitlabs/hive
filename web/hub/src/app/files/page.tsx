"use client";

import { Suspense } from "react";
import { FilesPageClient } from "@/components/files/files";
import { SkeletonPage } from "@/components/hive/panel";

export default function FilesPage() {
  return (
    <Suspense fallback={<SkeletonPage rows={3} />}>
      <FilesPageClient />
    </Suspense>
  );
}
