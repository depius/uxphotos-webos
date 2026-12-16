/* glibc 2.19 joins DT_REL and DT_JMPREL during eager binding. On ARM LLD's
   default order can put .ARM.exidx between them. Keep the tables adjacent
   at link time. The package gate checks the dynamic addresses and entries. */
SECTIONS
{
  .rel.plt : { *(.rel.plt) }
}
INSERT AFTER .rel.dyn;
