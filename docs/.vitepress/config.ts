import { defineConfig } from 'vitepress'
import { withMermaid } from 'vitepress-plugin-mermaid'

export default withMermaid(
  defineConfig({
    vite: {
      optimizeDeps: {
        include: ['mermaid'],
      },
    },
    title: 'reincarnate',
    description: 'Legacy software lifting framework',

    base: '/reincarnate/',

    srcExclude: ['**/CLAUDE.md'],

    themeConfig: {
      nav: [
        { text: 'Guide', link: '/introduction' },
        { text: 'Targets', link: '/targets/' },
        { text: 'rhi', link: 'https://docs.rhi.zone/' },
      ],

      sidebar: {
        '/': [
          {
            text: 'Guide',
            items: [
              { text: 'Introduction', link: '/introduction' },
              { text: 'Architecture', link: '/architecture' },
            ]
          },
          {
            text: 'Targets',
            items: [
              { text: 'Overview', link: '/targets/' },
              {
                text: 'Active',
                items: [
                  { text: 'Flash (AVM2)', link: '/targets/flash' },
                  { text: 'GameMaker (GML)', link: '/targets/gamemaker' },
                  {
                    text: 'Twine',
                    link: '/targets/twine',
                    items: [
                      { text: 'SugarCube', link: '/targets/sugarcube' },
                      { text: 'Harlowe', link: '/targets/harlowe' },
                    ]
                  },
                ]
              },
            ]
          },
          {
            text: 'Design',
            items: [
              { text: 'Type inference design', link: '/design/type-inference' },
              { text: 'Persistence & Saving', link: '/persistence' },
            ]
          },
        ]
      },

      socialLinks: [
        { icon: 'github', link: 'https://github.com/rhi-zone/reincarnate' }
      ],

      search: {
        provider: 'local'
      },

      editLink: {
        pattern: 'https://github.com/rhi-zone/reincarnate/edit/master/docs/:path',
        text: 'Edit this page on GitHub'
      },
    },
  }),
)
