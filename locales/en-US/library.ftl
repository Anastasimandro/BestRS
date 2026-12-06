### Library (task 16): the phone's eight tabs, the local filter and sort, and the
### per-tab empty/error states. The tab labels themselves are the desktop's navigation
### ids; only the controls and the demo probe are new here.

android-library-filter = Filter
android-library-filter-count = { $shown } of { $total }
android-library-clear = Clear filter
android-library-no-matches = No matches
android-library-sort-current = Sort: { $order }
android-library-sort-recent = Recent
android-library-sort-az = A–Z
android-library-sort-za = Z–A

### Debug builds only: the probe that fills the Library with local demo items so the
### filter, the sort and the states can be exercised on the phone before login (task 23)
### gives the tabs real account data. Release never compiles nor lays it out.
android-library-demo-title = Demo item { $n }
android-library-demo-artist = Demo artist { $n }
android-library-debug-seed = Fill demo library
android-library-debug-empty = Clear this tab
android-library-debug-error = Show a load error
