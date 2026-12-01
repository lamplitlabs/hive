"use client";

import { Suspense } from "react";
import { GetStartedPageClient } from "@/components/get-started/get-started";
import { SkeletonPage } from "@/components/hive/panel";

export default function GetStartedPage() {
  return (
    <Suspense fallback={<SkeletonPage rows={3} />}>
      <GetStartedPageClient />
    </Suspense>
  );
}
